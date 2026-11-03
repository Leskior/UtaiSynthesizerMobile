import { useTranslation } from "react-i18next";
import { useEffect, useRef } from "react";
import { useAppStore } from "../../store/app";
import { useProjectStore } from "../../store/project";
import { useHistoryStore } from "../../store/history";
import { ActionSheet } from "../common/ActionSheet";
import { formatDb, formatPan } from "../common/VolumeFader";
import { FADER_MIN_DB, FADER_MAX_DB } from "../../lib/constants";
import * as playback from "../../lib/audio/playback";
import { copyTrackToClipboard, pasteWithFeedback, clipboardKind } from "../../lib/clipboard";
import { openSegmentEditor } from "../../lib/workspaceActions";
import { VOCAL_LANGUAGES, DEFAULT_LANG_ID } from "../../lib/vocal/languages";
import { useVoiceModelStore } from "../../store/voice-models";
import { pickVoiceForTrack, backendLabel, backendOf } from "../../lib/vocal/voicePick";

export function TrackInspector({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const activeId = useAppStore(s => s.activeTrackId);
  const track = useProjectStore(s => s.tracks.find(tr => tr.id === activeId));
  const voices = useVoiceModelStore(s => s.models);
  const update = useProjectStore(s => s.updateTrack);
  const tracks = useProjectStore(s => s.tracks);
  const index = tracks.findIndex(tr => tr.id === activeId);
  const history = useHistoryStore.getState();
  const transaction = useRef(false);
  const beginEdit = () => { if (!transaction.current) { transaction.current = true; history.beginTransaction(); } };
  const finishEdit = () => { if (transaction.current) { transaction.current = false; history.commitTransaction(); } };
  const models = [...voices.sovits, ...voices.rvc];
  useEffect(() => {
    void useVoiceModelStore.getState().fetchModels();
    // Closing via backdrop or rotating can unmount a focused field before its blur event.
    return () => { if (transaction.current) { transaction.current = false; history.commitTransaction(); } };
  }, [history.commitTransaction]);
  return <ActionSheet title={t("mobile.trackSettings")} onClose={onClose}>
    {!track ? <p>{t("mobile.noTrack")}</p> : <div className="track-inspector-form">
      <label>{t("mobile.rename")}<input value={track.name} onFocus={beginEdit} onBlur={finishEdit} onChange={e => update(track.id, { name: e.target.value })} /></label>
      <div className="track-mute-solo"><button className={track.muted ? "active" : ""} aria-pressed={track.muted} onClick={() => { update(track.id, { muted: !track.muted }); playback.updateTrackAudibility(useProjectStore.getState().tracks); }}>M · {t("history.mute")}</button><button className={track.solo ? "active" : ""} aria-pressed={track.solo} onClick={() => { update(track.id, { solo: !track.solo }); playback.updateTrackAudibility(useProjectStore.getState().tracks); }}>S · {t("history.solo")}</button></div>
      <label>{t("mobile.volume")} <output>{formatDb(track.volumeDb, FADER_MIN_DB)}</output><input type="range" min={FADER_MIN_DB} max={FADER_MAX_DB} step="0.5" value={track.volumeDb} onPointerDown={beginEdit} onPointerUp={finishEdit} onPointerCancel={finishEdit} onBlur={finishEdit} onChange={e => { const v = Number(e.target.value); update(track.id, { volumeDb: v }); playback.updateTrackVolume(track.id, v); }} /></label>
      <label>{t("mobile.pan")} <output>{formatPan(track.pan)}</output><input type="range" min="-1" max="1" step="0.05" value={track.pan} onPointerDown={beginEdit} onPointerUp={finishEdit} onPointerCancel={finishEdit} onBlur={finishEdit} onChange={e => { const v = Number(e.target.value); update(track.id, { pan: v }); playback.updateTrackPan(track.id, v); }} /></label>
      {track.trackType === "vocal" && <>
        <label>{t("tracks.pickSinger")}<select value={track.voiceModel ? `${track.vocalParams?.backend ?? "sovits"}:${track.voiceModel}` : ""} onChange={e => { const model = models.find(m => `${backendOf(m)}:${m.name}` === e.target.value); if (model) pickVoiceForTrack(track.id, model); }}><option value="">{t("tracks.pickSinger")}</option>{models.map(m => <option key={`${backendOf(m)}:${m.name}`} value={`${backendOf(m)}:${m.name}`}>{m.name} · {backendLabel(m)}</option>)}</select></label>
        <label>{t("tracks.language")}<select value={track.vocalParams?.langId ?? DEFAULT_LANG_ID} onChange={e => useProjectStore.getState().setVocalParams(track.id, { langId: Number(e.target.value) })}>{VOCAL_LANGUAGES.map(l => <option key={l.id} value={l.id}>{t(`langs.${l.code}`)}</option>)}</select></label>
      </>}
      <div className="sheet-menu-items">{track.segments.map(segment => <button key={segment.id} onClick={() => { onClose(); openSegmentEditor(track.id, segment.id); }}>{t(segment.content.type === "notes" ? "mobile.pianoRoll" : "workflow.title")}<span className="mono">{Math.round(segment.startTick / 480) + 1}</span></button>)}</div>
      <div className="sheet-menu-items">
        <button onClick={() => { copyTrackToClipboard(track.id); onClose(); }}>{t("tracks.copyTrack")}</button>
        <button disabled={clipboardKind() !== "track"} onClick={() => { pasteWithFeedback(track.id); onClose(); }}>{t("tracks.pasteTrack")}</button>
        <button disabled={index <= 0} onClick={() => useProjectStore.getState().reorderTrack(index, index - 1)}>{t("mobile.moveUp")}</button>
        <button disabled={index >= tracks.length - 1} onClick={() => useProjectStore.getState().reorderTrack(index, index + 1)}>{t("mobile.moveDown")}</button>
        <button onClick={() => { useProjectStore.getState().removeTrack(track.id); onClose(); }}>{t("tracks.delete")}</button>
      </div>
    </div>}
  </ActionSheet>;
}
