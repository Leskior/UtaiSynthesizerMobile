import { useRef, useEffect, useState, type CSSProperties, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import { DawView } from "./DawView";
import { WorkflowEditor } from "../workflow/WorkflowEditor";
import { VocalEditor } from "./VocalEditor";
import { useAppStore } from "../../store/app";
import { useProjectStore } from "../../store/project";
import { loadSetting, saveSetting } from "../../lib/settings";
import "./DawWorkflowSplit.css";
import { Toolbar } from "./Toolbar";
import { dragSegmentDock, pullFullscreenDock, segmentDockHeight, SEGMENT_DOCK_DIVIDER, type SegmentDockEdge } from "../../lib/workspaceLayout";
import { usePointerDrag } from "../../lib/usePointerDrag";
import { Icon } from "../common/Icon";

// SynthV/OpenUTAU-style vertical split: the track arrangement (DawView) on top, and ONE per-segment editor
// docked as a RESIZABLE bottom panel — a node workflow editor or a vocal piano roll. The two
// views of a notes clip share the same dock height; audio clips keep their own preference. The
// track area REALLY shrinks when the panel opens/grows, so DawView's ResizeObserver chain self-corrects.

export function DawWorkflowSplit({ active }: { active: boolean }) {
  const { t } = useTranslation();
  const workflowSegmentId = useAppStore((s) => s.workflowSegmentId);
  const vocalSegmentId = useAppStore((s) => s.vocalSegmentId);
  const closeWorkflow = useAppStore((s) => s.closeWorkflow);
  const closeVocalEditor = useAppStore((s) => s.closeVocalEditor);
  const activePane = useAppStore((s) => s.activePane); // drives the active-pane cue on the divider
  const setActivePane = useAppStore((s) => s.setActivePane);
  const tracks = useProjectStore((s) => s.tracks);
  const splitRef = useRef<HTMLDivElement>(null);
  const [splitH, setSplitH] = useState(0); // measured container height; 0 = not yet measured
  const [initialHeight] = useState(() => ({
    vocal: loadSetting("utai.vocalPanelHeight", 460), workflow: loadSetting("utai.workflowPanelHeight", 460),
  }));
  const [share, setShare] = useState(() => ({
    vocal: loadSetting<number | null>("utai.vocalPanelShare", null),
    workflow: loadSetting<number | null>("utai.workflowPanelShare", null),
  }));
  const [edge, setEdge] = useState<SegmentDockEdge>(null);
  const [fullscreen, setFullscreen] = useState(false);
  const [dragPreview, setDragPreview] = useState<ReturnType<typeof dragSegmentDock> | null>(null);
  const dragRef = useRef<{
    startY: number; startH: number; fromFullscreen: boolean; releaseY: number | null;
    result: typeof dragPreview; segmentId: string;
  } | null>(null);

  const isVocal = vocalSegmentId != null;
  const segmentId = vocalSegmentId ?? workflowSegmentId;
  const panelOpen = segmentId != null;
  const editorPane = isVocal ? "vocal" : "workflow";
  const dockKind = isVocal || tracks.some(track => track.segments.some(seg => seg.id === segmentId && seg.content.type === "notes")) ? "vocal" : "workflow";

  // Close a docked editor if its segment vanishes out from under it (deleting it / its track / a load).
  useEffect(() => {
    if (workflowSegmentId && !tracks.some((t) => t.segments.some((s) => s.id === workflowSegmentId))) closeWorkflow();
    if (vocalSegmentId && !tracks.some((t) => t.segments.some((s) => s.id === vocalSegmentId))) closeVocalEditor();
  }, [tracks, workflowSegmentId, vocalSegmentId, closeWorkflow, closeVocalEditor]);

  useEffect(() => {
    dragRef.current = null;
    setDragPreview(null);
    if (!segmentId) {
      setFullscreen(false);
      setEdge(null);
    }
  }, [segmentId]);

  // Double-opening a clip from the timeline should show its editor even when the dock is parked below it.
  useEffect(() => {
    if (!fullscreen && edge === "bottom" && activePane === editorPane) setEdge(null);
  }, [edge, activePane, editorPane, fullscreen]);

  // Measure the normal slot, which keeps its size behind the fullscreen editor. Dragging out can
  // return straight to its upper boundary without guessing the heights of the app chrome.
  useEffect(() => {
    const el = splitRef.current;
    if (!el) return;
    const measure = () => setSplitH(el.clientHeight);
    measure();
    const ob = new ResizeObserver(measure);
    ob.observe(el);
    return () => ob.disconnect();
  }, []);

  const dock = segmentDockHeight(splitH, initialHeight[dockKind], share[dockKind]);
  const visibleEdge = !panelOpen ? null : dragPreview ? dragPreview.edge : edge;
  const fullEditor = active && panelOpen && fullscreen && !dragPreview;
  const collapsed = !fullEditor && visibleEdge === "bottom";
  const editorHeight = fullEditor || visibleEdge === "top" ? dock.full : collapsed ? 0 : dragPreview?.height ?? dock.height;
  const editorStyle = fullEditor ? undefined : { height: Math.min(editorHeight, dock.full) };
  const fullscreenLabel = t(fullEditor ? "vocalEditor.restore" : "vocalEditor.maximize");
  const toggleFullscreen = () => {
    if (dragRef.current) return;
    if (!fullEditor) {
      setFullscreen(true);
      setActivePane(editorPane);
    } else {
      setFullscreen(false);
      if (edge === "bottom") setActivePane("timeline");
    }
  };
  // The divider snaps only inside the ordinary arrangement slot. Only its button enters fullscreen.
  const commitPosition = ({ edge: next, height }: ReturnType<typeof dragSegmentDock>) => {
    setFullscreen(false);
    setEdge(next);
    if (next) setActivePane(next === "top" ? editorPane : "timeline");
    else if (dock.full && height > 0 && height < dock.full) {
      const ratio = height / dock.full;
      setShare(prev => ({ ...prev, [dockKind]: ratio }));
      saveSetting(`utai.${dockKind}PanelShare`, ratio);
    }
  };

  const onDividerDown = usePointerDrag<HTMLDivElement>({
    start: (e) => {
      if (!segmentId || !dock.full) return false;
      dragRef.current = { startY: e.clientY, startH: editorHeight, fromFullscreen: fullEditor, releaseY: null, result: null, segmentId };
    },
    move: (e) => {
      const d = dragRef.current;
      if (!d || d.segmentId !== segmentId) return;
      const pull = d.fromFullscreen ? pullFullscreenDock(dock.full, d.startY, e.clientY, d.releaseY, d.result?.edge ?? null) : null;
      if (d.fromFullscreen && !pull) return;
      if (pull) d.releaseY = pull.releaseY;
      const next = pull?.position ?? dragSegmentDock(dock.full, d.startH - (e.clientY - d.startY), d.result ? d.result.edge : edge);
      d.result = next;
      setDragPreview(next);
    },
    end: () => {
      const d = dragRef.current;
      if (d?.segmentId === segmentId && d?.result) commitPosition(d.result);
      dragRef.current = null;
      setDragPreview(null);
    },
  });
  const onDividerKey = (e: KeyboardEvent) => {
    if (!["ArrowUp", "ArrowDown", "Home", "End"].includes(e.key)) return;
    e.preventDefault();
    e.stopPropagation();
    if (dragRef.current || !dock.full) return;
    if (e.key === "Home") commitPosition({ edge: "bottom", height: 0 });
    else if (fullEditor) {
      if (e.key === "ArrowDown") commitPosition({ edge: "top", height: dock.full });
    } else if (e.key === "End") commitPosition({ edge: "top", height: dock.full });
    else if (e.key === "ArrowUp" && edge === "bottom") {
      setEdge(null);
      setActivePane(editorPane);
    } else commitPosition(dragSegmentDock(dock.full, editorHeight + (e.key === "ArrowUp" ? 24 : -24), edge));
  };
  const dockState = fullEditor ? " editor-snapped editor-fullscreen" : visibleEdge === "top" ? " editor-snapped" : collapsed ? " editor-collapsed" : "";

  return (
    <div className="daw-workspace" data-empty={!tracks.length} data-editor-fullscreen={fullEditor || undefined} inert={!active}>
      <Toolbar />
      <div className="daw-split-slot" ref={splitRef}>
        <div className={`daw-split pane-${activePane}${panelOpen ? " panel-open" : ""}${dockState}`}
          style={{ "--dock-divider-height": `${SEGMENT_DOCK_DIVIDER}px` } as CSSProperties}>
          <DawView active={active} />
          {panelOpen && (
            <>
              <div className="workflow-divider-bar">
                <button type="button" className="dock-action dock-maximize" aria-label={fullscreenLabel} title={fullscreenLabel}
                  aria-controls="daw-segment-editor" onClick={toggleFullscreen}><Icon name={fullEditor ? "restore" : "maximize"} size={14} /></button>
                <div className="workflow-divider" tabIndex={0} role="separator" aria-orientation="horizontal"
                  aria-controls="daw-segment-editor" aria-label={t("mobile.resizeEditor")} title={t("mobile.resizeEditorHint")}
                  aria-description={t("mobile.resizeEditorHint")}
                  aria-valuemin={0} aria-valuemax={100} aria-valuenow={dock.full ? Math.min(100, Math.round(editorHeight / dock.full * 100)) : 0}
                  aria-valuetext={fullEditor ? t("mobile.editorFullscreen") : collapsed ? t("mobile.editorCollapsed") : undefined}
                  onPointerDown={onDividerDown} onKeyDown={onDividerKey} />
                <button type="button" className="dock-action dock-close" aria-label={t("mobile.closeEditor")} title={t("mobile.closeEditor")}
                  onClick={isVocal ? closeVocalEditor : closeWorkflow}><Icon name="close" size={14} /></button>
              </div>
              {/* Remount on part switch so each editor gets that part's view/undo/save scope. */}
              {isVocal ? (
                <VocalEditor key={vocalSegmentId} segmentId={vocalSegmentId!} style={editorStyle}
                  onOpenWorkflow={() => useAppStore.getState().openWorkflow(vocalSegmentId!)} />
              ) : (
                <WorkflowEditor key={workflowSegmentId} segmentId={workflowSegmentId!} style={editorStyle} />
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
