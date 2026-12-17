import { useEffect, useRef, useCallback, useState } from "react";
import { invoke } from "../../lib/invoke";
import { useProjectStore, useTimeAxis } from "../../store/project";
import { useAudioStore } from "../../store/audio";
import { useAppStore } from "../../store/app";
import { useHistoryStore } from "../../store/history";
import { useWorkflowStore } from "../../store/workflow";
import { useTranslation } from "react-i18next";
import * as playback from "../../lib/audio/playback";
import { collectDirtyVocals, renderDirtyVocals, splitSegmentVocalAware, preflightVocalModels } from "../../lib/vocal/vocalRender";
import { copySelectedSegments, cutSelectedSegments, pasteWithFeedback } from "../../lib/clipboard";
import { formatBarBeat, type TimeAxis } from "../../lib/timeAxis";
import { contentEndTick } from "../../lib/trackLayout";
import { sliceLaneGroupAtPlayhead, deleteLanePiece, liveSelectedLane } from "../../lib/laneEdit";
import { Dropdown } from "../common/Dropdown";
import { OverviewMap } from "./OverviewMap";
import "./Toolbar.css";
import { Icon } from "../common/Icon";
import { ActionSheet } from "../common/ActionSheet";
import { useWorkspaceStore } from "../../store/workspace";
import { addVocalToWorkspace, importWorkspaceAudio, openSegmentEditor } from "../../lib/workspaceActions";
import { importScoreFile } from "../../lib/vocal/import";
import { routeUndo, routeRedo } from "../../store/history";
import { TrackInspector } from "./TrackInspector";
import { PartList } from "./WorkspaceWelcome";
import { useStudioLabels } from "../../i18n/studio";
import { useControlLabels } from "./controlLabels";

// Editable time-signature options (house-styled custom Dropdown — no native <select>). Numerator 1–16
// covers every common meter (5/4, 7/8, 12/8, …); denominator is restricted to powers of two — the only
// values for which TICKS_PER_BEAT*4/den is a whole tick count (den=8 ⇒ 240 ticks/beat, 1440/bar).
const TS_NUM_OPTIONS = Array.from({ length: 16 }, (_, i) => ({ value: i + 1, label: String(i + 1) }));
const TS_DEN_OPTIONS = [2, 4, 8, 16].map((d) => ({ value: d, label: String(d) }));

export function Toolbar() {
  const [toolsOpen, setToolsOpen] = useState(false);
  const [addOpen, setAddOpen] = useState(false);
  const { timelineTool, setTimelineTool, setInspectorOpen, inspectorOpen, view } = useWorkspaceStore();
  const { t } = useTranslation();
  const labels = useControlLabels();
  const studio = useStudioLabels();
  const inEditor = view === "editor";
  const toolsTitle = inEditor ? studio.select : t("mobile.partActions");
  const { tempo, setTempo, playheadTick, setPlayhead, timeSignature, setTimeSignature } =
    useProjectStore();
  const timeAxis = useTimeAxis();
  const vZoom = useAppStore(s => s.vZoom);
  const { isPlaying, setPlaying, seeking, scheduleVersion, preparing } = useAudioStore();
  const { selectedSegment, clearSelection, snapSegments, snapPlayhead, toggleSnapSegments, toggleSnapPlayhead, workflowSegmentId } = useAppStore();
  const { deleteSegments } = useProjectStore();
  const animRef = useRef<number>(0);
  const baseTickRef = useRef(0);
  const baseTimeRef = useRef(0);
  const animatingRef = useRef(false);
  const wasPlayingRef = useRef(false);
  // Content extent (last segment box end) the playhead runs to — the transport stops when the PLAYHEAD
  // reaches here, NOT when the audio sources end, so a ② vocal stem shorter than its box plays through the
  // silent tail to the segment end instead of pausing mid-segment (the premature-pause ghost). Cached +
  // refreshed at play-start / on a structural (scheduleVersion) edit so the rAF doesn't recompute per frame.
  const contentEndRef = useRef(0);

  // Playhead advance loop during playback.
  useEffect(() => {
    if (!isPlaying) {
      animatingRef.current = false;
      cancelAnimationFrame(animRef.current);
      wasPlayingRef.current = false;
      return;
    }

    baseTickRef.current = playheadTick;
    baseTimeRef.current = !wasPlayingRef.current
      ? playback.getScheduleTimeOrigin()
      : playback.getContextTime();
    wasPlayingRef.current = true;
    animatingRef.current = true;
    contentEndRef.current = contentEndTick(useProjectStore.getState().tracks);

    // Store updates also redraw the timeline and piano roll. Pace those visual updates on Android.
    const visualIntervalMs = /Android/i.test(navigator.userAgent) ? 32 : 0;
    let lastVisualUpdate = -Infinity;
    const animate = (frameTime: number) => {
      if (!animatingRef.current) return;
      if (useAudioStore.getState().seeking) {
        // The user is dragging the playhead — pin the baseline to the dragged position so
        // the rAF doesn't clobber it; audio reschedules from here once the drag is released.
        baseTickRef.current = useProjectStore.getState().playheadTick;
        baseTimeRef.current = playback.getContextTime();
      } else {
        const elapsed = playback.getContextTime() - baseTimeRef.current;
        const tick = Math.round(baseTickRef.current + playback.secondsToTicks(elapsed, tempo));
        // Check the end against the audio clock even when this frame skips the visual update.
        const end = contentEndRef.current;
        if (end > 0 && tick >= end) {
          animatingRef.current = false;
          setPlayhead(end);
          onPlaybackEnded();
          return;
        }
        if (frameTime - lastVisualUpdate >= visualIntervalMs) {
          lastVisualUpdate = frameTime;
          setPlayhead(tick);
        }
      }
      animRef.current = requestAnimationFrame(animate);
    };
    animRef.current = requestAnimationFrame(animate);

    return () => {
      animatingRef.current = false;
      cancelAnimationFrame(animRef.current);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isPlaying, tempo]);

  // Reschedule playback from the CURRENT playhead with the latest tracks (read fresh via getState).
  // Web Audio sources are scheduled once at play-start, so anything that changes what plays when —
  // a seek, or a committed clip move/resize/delete — needs the graph torn down and rescheduled.
  // Natural end of playback: pause AND rest the playhead exactly at the content end. The rAF advance
  // stops a few ticks short of the true end (undershoot), which would make the next Play schedule a
  // ~0-length tail and instantly re-pause (the visible "play→pause" flicker); snapping removes that.
  const onPlaybackEnded = useCallback(() => {
    // Ignore a natural end that fires mid-seek — the seek reschedules from the new position on
    // release; stopping/snapping here would clobber the drag and silently kill playback.
    if (useAudioStore.getState().seeking) return;
    const end = contentEndTick(useProjectStore.getState().tracks);
    // The natural end is the PLAYHEAD reaching the content extent, NOT the audio sources ending. When the
    // audio finishes BEFORE the content extent (a ② vocal stem shorter than its segment box), the sources'
    // onAllEnded fires mid-segment — IGNORE it and keep playing; the rAF advances the playhead through the
    // silent tail and calls back here once it actually reaches `end`. This fixes the premature pause +
    // playhead jump the instant the last note finished.
    if (end > 0 && useProjectStore.getState().playheadTick < end - 1) return;
    animatingRef.current = false;
    setPlaying(false);
    if (end > 0) setPlayhead(end);
  }, [setPlaying, setPlayhead]);

  const rescheduleNow = useCallback((overrideTick?: number) => {
    if (!useAudioStore.getState().isPlaying) return;
    const tp = useProjectStore.getState().tempo;
    // Live position from the AUDIO clock, NOT the store playhead: under main-thread jank (e.g. loading a
    // new track) the rAF that advances the store playhead lags behind the audio, and rescheduling from a
    // STALE (behind) tick replays a sliver of already-heard audio — the "ghosting" under load. baseTick/
    // baseTime are kept current by the playhead rAF (incl. while seeking), so this stays correct.
    // EXCEPTION — a SEEK release passes the store playhead as overrideTick: a click-seek landing inside
    // a jank burst may never get a rAF frame to pin baseTickRef, and extrapolating would reschedule
    // from the stale pre-seek position. The drag's final position is authoritative there.
    const tick = overrideTick !== undefined
      ? overrideTick
      : Math.round(baseTickRef.current + playback.secondsToTicks(playback.getContextTime() - baseTimeRef.current, tp));
    if (overrideTick !== undefined) {
      baseTickRef.current = overrideTick;
      baseTimeRef.current = playback.getContextTime();
    }
    const tr = useProjectStore.getState().tracks;
    const af = useAudioStore.getState().audioFiles;
    playback.playAllTracks(tr, af, tick, tp, onPlaybackEnded).then((result) => {
      if (result === "started") {
        // Anchor the playhead to the audio's ACTUAL origin — playAllTracks' scheduleTimeOrigin (the `now`
        // it scheduled from), NOT this resolve time. playAllTracks may AWAIT an async buffer decode (e.g. a
        // lane Output just reconnected mid-playback), so getContextTime() here lands well AFTER the audio's
        // `now`; anchoring to it left the playhead lagging the audio by the decode time — the playhead
        // "jumped back" while the audio kept going. Using the schedule origin keeps them locked together.
        const origin = playback.getScheduleTimeOrigin();
        baseTickRef.current = tick;
        baseTimeRef.current = origin;
        wasPlayingRef.current = true;
      } else if (result === "empty") {
        // Nothing left to play (content deleted/moved, or everything naturally ended during the
        // scheduling awaits) → stop, don't run away. EXCEPT mid-seek: onPlaybackEnded deliberately
        // no-ops while seeking (the release reschedules from the drop position) — stopping here would
        // defeat that; the release's own rescheduleNow re-evaluates with seeking false.
        if (!useAudioStore.getState().seeking) setPlaying(false);
      }
      // result === "superseded": a NEWER reschedule already bumped the generation and now owns playback — do
      // NOTHING (don't stop, don't re-anchor). Stopping here flipped isPlaying off while the newer schedule's
      // audio kept playing — the "playback stops in place but audio keeps going" ghost, especially at
      // render-completion when several deposits reschedule in quick succession and overlap.
    });
  }, [onPlaybackEnded, setPlaying]);

  // When a seek ends during playback, reschedule audio from the new playhead position (passed as the
  // override — see rescheduleNow — so a jank-delayed click-seek can't extrapolate a stale tick).
  const prevSeekingRef = useRef(false);
  useEffect(() => {
    const wasSeeking = prevSeekingRef.current;
    prevSeekingRef.current = seeking;
    if (wasSeeking && !seeking && isPlaying) rescheduleNow(useProjectStore.getState().playheadTick);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [seeking]);

  // Reschedule when a committed clip edit (move/resize/delete) changed segment timing mid-playback.
  useEffect(() => {
    if (scheduleVersion === 0) return; // initial mount — nothing scheduled yet
    contentEndRef.current = contentEndTick(useProjectStore.getState().tracks); // structural edit moved the end
    if (useAudioStore.getState().seeking) return; // an active seek reschedules on its own release
    rescheduleNow();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scheduleVersion]);

  const playPendingRef = useRef(false);
  // ② Auto-render-on-Play (S55): while the pre-play batch of changed vocal tracks bakes, the play button
  // shows a "rendering" state and a second press CANCELS it (renders can be long). abortRef flips on that
  // second press; renderingRef gates the button into cancel-mode; the local state drives the pulse class.
  const autoRenderingRef = useRef(false);
  const autoRenderAbortRef = useRef(false);
  const [autoRendering, setAutoRendering] = useState(false);
  const handleTogglePlay = async () => {
    if (isPlaying) {
      animatingRef.current = false;
      playback.stopPlayback();
      setPlaying(false);
      return;
    }
    // A second Play/Space press WHILE the pre-play auto-render runs → cancel the batch and DON'T start
    // playback. cancel_voice aborts the in-flight GPU render; renderDirtyVocals bails between/within items.
    if (autoRenderingRef.current) {
      autoRenderAbortRef.current = true;
      void invoke("cancel_voice").catch(() => {});
      return;
    }

    if (playPendingRef.current) return;
    playPendingRef.current = true;
    // S60-3: visible "preparing" state for the whole request→sound window (auto-render +
    // stretch regeneration + buffer decode) — the first play of a big project sat here for
    // seconds with zero feedback, reading as a hang (§user).
    useAudioStore.getState().setPreparing(true);

    try {
      // Bake vocal tracks whose notes/params CHANGED since their last render (skip unchanged — the v1
      // render-on-play convenience). Skipped entirely when nothing is dirty (zero added latency), or when a
      // workflow (audio-clip) render is running — its SVC node shares the Rust voice guard, so starting a
      // vocal render would cross-kill it (better to play with the existing bakes than break that render).
      const dirty = collectDirtyVocals(tempo);
      const workflowBusy = Object.values(useWorkflowStore.getState().executions).some((e) => e?.status === "running");
      if (dirty.length > 0 && !workflowBusy) {
        // S66: missing core models → the one-click dialog; don't start playback either (the
        // stale/missing bakes would mislead — the user asked to hear the CURRENT notes).
        if (!(await preflightVocalModels())) return;
        autoRenderAbortRef.current = false;
        autoRenderingRef.current = true;
        setAutoRendering(true);
        useAppStore.getState().showToast(t("vocalEditor.render.autoRendering"), "info");
        try {
          const result = await renderDirtyVocals(dirty, tempo, t("vocalEditor.render.laneLabel"), {
            shouldCancel: () => autoRenderAbortRef.current,
          });
          if (result.cancelled || result.failed > 0) return;
          if (collectDirtyVocals(useProjectStore.getState().tempo).length > 0) return;
        } finally {
          autoRenderingRef.current = false;
          setAutoRendering(false);
        }
        if (autoRenderAbortRef.current) return; // user cancelled the batch → don't start playback
      }

      // Read FRESH state — a bake just deposited (it changes what plays / the content extent), and the
      // playhead / tempo may have changed during the await. tempo MUST be fresh too: the playhead-advance
      // effect uses the reactive (post-await) tempo, so scheduling with the stale closure tempo would
      // desync the audio from the playhead if the user edited BPM mid-render.
      const st = useProjectStore.getState();
      const freshTracks = st.tracks;
      const ph = st.playheadTick;
      const freshTempo = st.tempo;
      // If the playhead is at/after the end of all content, restart from the beginning (rather than
      // starting at the end with nothing to play → instant auto-pause flicker).
      const end = contentEndTick(freshTracks);
      const startTick = end > 0 && ph >= end ? 0 : ph;
      if (startTick !== ph) setPlayhead(startTick);
      const result = await playback.playAllTracks(
        freshTracks,
        useAudioStore.getState().audioFiles,
        startTick,
        freshTempo,
        onPlaybackEnded,
      );
      if (result === "started") {
        setPlaying(true);
      }
    } finally {
      playPendingRef.current = false;
      useAudioStore.getState().setPreparing(false);
    }
  };

  const handleReturnToStart = () => {
    animatingRef.current = false;
    playback.stopPlayback();
    setPlaying(false);
    setPlayhead(0);
  };

  const handleSplit = () => {
    // A LIVE selected sub-lane group takes priority: Ctrl+K slices the LANE (non-destructive, at the
    // playhead) rather than the parent segment — the main-track split gesture, constrained to the lane.
    // liveSelectedLane() guards against a stale lane (track collapsed / render cleared) silently slicing an
    // invisible lane instead of splitting the segment; it clears the stale selection and returns null.
    const lane = liveSelectedLane();
    if (lane) {
      sliceLaneGroupAtPlayhead(lane.trackId, lane.segmentId, lane.outputNodeId);
      return;
    }
    if (!selectedSegment) return;
    // ② A notes (vocal) segment now splits too: the store partitions its notes + pitchDev/param curves at the
    // playhead, giving fresh ids + rebased ticks, and SNAPS a mid-note split to that note's end (§user). The
    // baked stem is CARRIED + windowed (no re-render) via splitSegmentVocalAware, which also applies the DIRTY
    // guard (a stale bake is never windowed clean — it re-renders). audioClip + notes both go through it.
    splitSegmentVocalAware(selectedSegment.trackId, selectedSegment.segmentId, playheadTick, tempo);
  };

  const handleDelete = () => {
    // A LIVE selected sub-lane group takes priority: Delete removes the clicked PIECE → silence
    // (non-destructive). Same stale-lane guard as split (else it would silence an invisible lane instead
    // of deleting the segment).
    const lane = liveSelectedLane();
    if (lane) {
      deleteLanePiece(lane.trackId, lane.segmentId, lane.outputNodeId, lane.clipIndex);
      return;
    }
    // Delete the ENTIRE multi-selection (keyboard Del / toolbar button); fall back to the PRIMARY
    // selection when the multi-set is empty — selectLane anchors only selectedSegment, so a stale-lane
    // Delete must fall through to the SEGMENT (the documented contract, matching Ctrl+K) instead of a
    // silent no-op.
    const selSet = useAppStore.getState().selectedSegments;
    const primary = useAppStore.getState().selectedSegment;
    const targets = selSet.length > 0 ? selSet : primary ? [primary] : [];
    if (targets.length === 0) return;
    deleteSegments(targets.map((s) => ({ trackId: s.trackId, segmentId: s.segmentId })));
    clearSelection();
    if (useAudioStore.getState().isPlaying) useAudioStore.getState().bumpSchedule();
  };

  const togglePlayRef = useRef(handleTogglePlay);
  togglePlayRef.current = handleTogglePlay;
  const splitRef = useRef(handleSplit);
  splitRef.current = handleSplit;
  const deleteRef = useRef(handleDelete);
  deleteRef.current = handleDelete;
  const selRef = useRef(selectedSegment);
  selRef.current = selectedSegment;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Don't hijack keys while typing in a field (the BPM input, dialogs, etc.) — otherwise
      // forward-Delete in a text field would wipe the whole segment selection (no undo).
      const el = e.target as HTMLElement | null;
      if (el && (el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.tagName === "SELECT" || el.isContentEditable)) {
        return;
      }
      // Delete is pane-scoped: when a bottom-dock editor pane is FOCUSED (workflow OR ② vocal), Delete
      // acts THERE (ReactFlow node / vocal note, each gated on the same activePane) — never ALSO on a
      // timeline segment. ⚠ The guard is `!== "timeline"` (NOT `=== "workflow"`): with the vocal pane a
      // third value, an `=== "workflow"` check would let the timeline Delete FIRE while the vocal editor is
      // focused → it would delete the whole segment being edited (catastrophic silent loss, §9.6 blocker).
      // Ctrl+K has NO node-editor meaning so it is not gated for workflow, but IS bailed for vocal (below).
      if (useAppStore.getState().activePane !== "timeline" && e.key === "Delete") {
        return;
      }
      if (e.key === " ") {
        e.preventDefault();
        togglePlayRef.current();
      } else if (e.key === "Delete" && selRef.current) {
        deleteRef.current();
      } else if (e.key === "k" && e.ctrlKey && selRef.current) {
        // ② In the vocal pane Ctrl+K belongs to the editor (note split, future) — never slice the timeline
        // segment underneath (§9.6 "Ctrl+K 对 vocal pane 关掉").
        if (useAppStore.getState().activePane === "vocal") return;
        // Ctrl+K is ungated across panes (no node-editor meaning), but in the workflow pane only slice
        // when the SELECTED segment IS the one whose workflow is open. Selection and the open segment can
        // diverge (click another clip, then click back into the panel) — without this guard Ctrl+K would
        // silently slice a different, possibly off-screen segment the panel isn't even showing, and the
        // split wouldn't be Ctrl+Z-undoable while the pane owns undo. Opening a workflow selects that same
        // segment, so the normal "slice the segment I'm editing" case still works.
        if (
          useAppStore.getState().activePane === "workflow" &&
          selRef.current.segmentId !== useAppStore.getState().workflowSegmentId
        ) {
          return;
        }
        e.preventDefault();
        splitRef.current();
      } else if (e.ctrlKey && !e.shiftKey && !e.altKey && ["c", "x", "v"].includes(e.key.toLowerCase())) {
        // S61 arrangement clipboard. Timeline-pane ONLY: the vocal editor owns note copy/paste under
        // activePane === "vocal" (VocalEditor keydown), and the workflow pane deliberately has no
        // clipboard — same `!== "timeline"` posture as Delete above (never fire under another pane).
        // toLowerCase: CapsLock reports "C"/"X"/"V" (the VocalEditor twin already normalizes).
        if (useAppStore.getState().activePane !== "timeline") return;
        e.preventDefault();
        const k = e.key.toLowerCase();
        if (k === "c") copySelectedSegments();
        else if (k === "x") cutSelectedSegments();
        else pasteWithFeedback();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  const transportLabel = autoRendering ? t("vocalEditor.render.autoRenderingCancel") : preparing
    ? t("transport.preparing") : t(isPlaying ? "mobile.pause" : "mobile.play");
  return (
    <>
    <div className="toolbar studio-transport">
      <div className="toolbar-section transport">
        <button
          className="transport-btn"
          aria-label={t("mobile.returnStart")}
          title={t("mobile.returnStart")}
          onClick={handleReturnToStart}
        >
          <span className="transport-icon icon-return" />
        </button>
        <button
          className={`transport-btn play ${isPlaying ? "playing" : ""} ${autoRendering ? "rendering" : ""} ${preparing && !autoRendering ? "preparing" : ""}`}
          onClick={handleTogglePlay}
          aria-label={transportLabel}
          title={transportLabel}
          aria-busy={preparing && !autoRendering}
          disabled={preparing && !autoRendering && !isPlaying}
        >
          {autoRendering ? <span className="control-stop" aria-hidden="true" />
            : preparing ? <span className="control-wait" aria-hidden="true" />
            : <span className={`transport-icon ${isPlaying ? "icon-pause" : "icon-play"}`} aria-hidden="true" />}
          <span className="transport-caption">{autoRendering ? labels.cancel : preparing ? labels.preparing : isPlaying ? labels.pause : labels.play}</span>
        </button>
      </div>

      <OverviewMap />

      <div className="toolbar-divider" />

      <div className="toolbar-section tempo-section">
        <label className="toolbar-label" htmlFor="studio-tempo">{t("toolbar.bpm")}</label>
        <input
          id="studio-tempo"
          type="number"
          className="tempo-input mono"
          aria-label={t("toolbar.bpm")}
          inputMode="numeric"
          value={tempo}
          min={20}
          max={400}
          step={1}
          // BPM typing/spinning fires onChange repeatedly and rescales every clip each time — coalesce
          // the whole edit-session into ONE undo step (focus → begin, blur/Enter → commit), and anchor
          // the rescale base (beginTempoScale) so intermediate keystrokes ("1"→"12"→"120") scale from
          // the session-start geometry instead of compounding.
          onFocus={() => { useHistoryStore.getState().beginTransaction(); useProjectStore.getState().beginTempoScale(); }}
          onBlur={() => { useProjectStore.getState().endTempoScale(); useHistoryStore.getState().commitTransaction(); }}
          onKeyDown={(e) => { if (e.key === "Enter") (e.target as HTMLInputElement).blur(); }}
          onChange={(e) => setTempo(Number(e.target.value))}
        />
      </div>

      <div className="toolbar-section time-sig">
        <Dropdown
          className="timesig-dd"
          value={timeSignature[0]}
          options={TS_NUM_OPTIONS}
          onChange={(n) => setTimeSignature(n, timeSignature[1])}
        />
        <span className="mono time-sig-slash">/</span>
        <Dropdown
          className="timesig-dd"
          value={timeSignature[1]}
          options={TS_DEN_OPTIONS}
          onChange={(d) => setTimeSignature(timeSignature[0], d)}
        />
      </div>

      <div className="toolbar-divider" />

      <div className="toolbar-section position-section">
        <label className="toolbar-label">{t("toolbar.position")}</label>
        <span className="mono position-display" aria-label={t("toolbar.position")}>
          {formatPosition(playheadTick, timeAxis)}
        </span>
      </div>

      <div className="toolbar-divider" />

      <div className="toolbar-section snap-section">
        <label className="toolbar-label">{t("toolbar.snap")}</label>
        <button
          className={`snap-toggle ${snapSegments ? "active" : ""}`}
          onClick={toggleSnapSegments}
          aria-pressed={snapSegments}
          aria-label={t("toolbar.snapClipTip")}
        >
          {/* magnet — clip snapping */}
          <svg viewBox="0 0 24 24" width="15" height="15" aria-hidden="true">
            <path fill="currentColor" d="M3 7v6a9 9 0 0 0 18 0V7h-4v6a5 5 0 0 1-10 0V7z M3 3h4v4H3z M17 3h4v4h-4z" />
          </svg>
        </button>
        <button
          className={`snap-toggle ${snapPlayhead ? "active" : ""}`}
          onClick={toggleSnapPlayhead}
          aria-pressed={snapPlayhead}
          aria-label={t("toolbar.snapPlayheadTip")}
        >
          {/* playhead marker — playhead snapping */}
          <svg viewBox="0 0 24 24" width="15" height="15" aria-hidden="true">
            <path fill="currentColor" d="M6 3h12l-6 7z M11 9h2v12h-2z" />
          </svg>
        </button>
      </div>

      <div className="toolbar-divider" />

      {!inEditor && <div className="toolbar-section edit-section">
        <button
          className="toolbar-btn"
          onClick={handleSplit}
          disabled={!selectedSegment}
        >
          {t("toolbar.split")}
        </button>
        <button
          className="toolbar-btn"
          onClick={handleDelete}
          disabled={!selectedSegment}
        >
          {t("toolbar.delete")}
        </button>
      </div>}

      <div className="toolbar-spacer" />
      <div className={`studio-tools${view === "editor" ? " editor-tools" : ""}`}>
        <button className="chrome-icon studio-zoom" aria-label={t("mobile.zoomOut")} onClick={() => { const s = useAppStore.getState(); s.setZoom(s.zoom / 1.25); }}><Icon name="zoomOut" size={18} /></button>
        <button className="chrome-icon studio-zoom" aria-label={t("mobile.zoomIn")} onClick={() => { const s = useAppStore.getState(); s.setZoom(s.zoom * 1.25); }}><Icon name="zoomIn" size={18} /></button>
        <button className={`chrome-icon studio-secondary-tools ${!inEditor && timelineTool === "edit" ? "active" : ""}`}
          aria-label={toolsTitle} title={toolsTitle} aria-haspopup="dialog" aria-expanded={toolsOpen} onClick={() => setToolsOpen(true)}>
          <Icon name={inEditor ? "arrange" : "settings"} size={18} /><span>{inEditor ? studio.parts : labels.tools}</span>
        </button>
        <button className="chrome-icon studio-add" aria-label={t("mobile.addMaterial")} title={t("mobile.addMaterial")} aria-haspopup="dialog" aria-expanded={addOpen} onClick={() => setAddOpen(true)}>
          <Icon name="plus" size={20} /><span>{labels.add}</span>
        </button>
      </div>
    </div>
    <div className={`workspace-status control-status${autoRendering || preparing ? " is-busy" : ""}`}>
      <span className="gesture-hint" role="status">{autoRendering || preparing ? transportLabel : t(inEditor ? workflowSegmentId ? "mobile.workflowHint" : "mobile.handHint" : timelineTool === "navigate" ? "mobile.browseHint" : "mobile.editHint")}</span>
      <button className="status-project" aria-haspopup="dialog" onClick={() => setToolsOpen(true)}>{inEditor ? studio.select : t(timelineTool === "navigate" ? "mobile.browse" : "mobile.editMode")} <span aria-hidden="true">▾</span></button>
    </div>
    {toolsOpen && <ActionSheet title={toolsTitle} className="studio-control-sheet" onClose={() => setToolsOpen(false)}>
      {inEditor ? <PartList onPick={() => setToolsOpen(false)} /> : <>
        <div className="sheet-tabs">
          <button className={timelineTool === "navigate" ? "active" : ""} aria-pressed={timelineTool === "navigate"} onClick={() => setTimelineTool("navigate")}><Icon name="hand" size={16} /> {t("mobile.browse")}</button>
          <button className={timelineTool === "edit" ? "active" : ""} aria-pressed={timelineTool === "edit"} onClick={() => setTimelineTool("edit")}><Icon name="select" size={16} /> {t("mobile.editMode")}</button>
        </div>
        <p className="settings-note">{t(timelineTool === "navigate" ? "mobile.browseHint" : "mobile.editHint")}</p>
        <div className="sheet-menu-items">
          <button disabled={!selectedSegment} onClick={() => { if (selectedSegment) openSegmentEditor(selectedSegment.trackId, selectedSegment.segmentId); setToolsOpen(false); }}><span>{t("mobile.openEditor")}</span><Icon name="editor" /></button>
          <button onClick={() => { setToolsOpen(false); setInspectorOpen(true); }}><span>{t("mobile.trackSettings")}</span><Icon name="settings" /></button>
        </div>
        <div className="control-edit-pair">
          <button disabled={!selectedSegment} onClick={() => { handleSplit(); setToolsOpen(false); }}>{t("toolbar.split")}</button>
          <button className="control-delete" disabled={!selectedSegment} onClick={() => { handleDelete(); setToolsOpen(false); }}>{t("toolbar.delete")}</button>
        </div>
      </>}
      <label className="sheet-meter">{t("mobile.timeSignature")}<select aria-label={t("mobile.beatsPerBar")} value={timeSignature[0]} onChange={e => setTimeSignature(Number(e.target.value), timeSignature[1])}>{TS_NUM_OPTIONS.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}</select><span>/</span><select aria-label={t("mobile.beatUnit")} value={timeSignature[1]} onChange={e => setTimeSignature(timeSignature[0], Number(e.target.value))}>{TS_DEN_OPTIONS.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}</select></label>
      <label className="sheet-meter">{t("mobile.trackHeight")}<input type="range" min="0.5" max="3" step="0.1" value={vZoom} onChange={e => useAppStore.getState().setVZoom(Number(e.target.value))} /></label>
      <div className="sheet-menu-items">
        <button onClick={() => { routeUndo(); setToolsOpen(false); }}>{t("menu.undo")}<Icon name="undo" /></button>
        <button onClick={() => { routeRedo(); setToolsOpen(false); }}>{t("menu.redo")}<Icon name="redo" /></button>
        <button aria-pressed={snapSegments} onClick={toggleSnapSegments}>{t("toolbar.snapClipTip")}<span>{snapSegments ? "✓" : "—"}</span></button>
        <button aria-pressed={snapPlayhead} onClick={toggleSnapPlayhead}>{t("toolbar.snapPlayheadTip")}<span>{snapPlayhead ? "✓" : "—"}</span></button>
      </div>
    </ActionSheet>}
    {addOpen && <ActionSheet title={t("mobile.addMaterial")} onClose={() => setAddOpen(false)}><div className="sheet-menu-items">
      <button onClick={() => { setAddOpen(false); addVocalToWorkspace(); }}><Icon name="note" /><span>{t("mobile.createVocal")}</span><Icon name="plus" /></button>
      <button onClick={() => { setAddOpen(false); void importWorkspaceAudio(); }}><Icon name="audio" /><span>{t("toolbar.importAudio")}</span><Icon name="plus" /></button>
      <button onClick={() => { setAddOpen(false); void importScoreFile(); }}><Icon name="editor" /><span>{t("menu.import")}</span><Icon name="plus" /></button>
    </div></ActionSheet>}
    {inspectorOpen && <TrackInspector onClose={() => setInspectorOpen(false)} />}
    </>
  );
}

// bar:beat:sub via the meter authority — identical to the old fixed 480-based math for 4/4, but a 6/8 bar
// now reads 6 beats of 240 ticks. `sub` is a 0-based quarter-of-beat. Shared with the ② vocal-editor playhead.
const formatPosition = (tick: number, axis: TimeAxis): string => formatBarBeat(axis, tick);
