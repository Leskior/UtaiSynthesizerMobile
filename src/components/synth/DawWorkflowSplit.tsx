import { useRef, useEffect, useState, type CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import { DawView } from "./DawView";
import { WorkflowEditor } from "../workflow/WorkflowEditor";
import { VocalEditor } from "./VocalEditor";
import { useAppStore } from "../../store/app";
import { useProjectStore } from "../../store/project";
import { loadSetting, saveSetting } from "../../lib/settings";
import "./DawWorkflowSplit.css";
import { Toolbar } from "./Toolbar";
import { dragSegmentDock, segmentDockHeight, SEGMENT_DOCK_DIVIDER, type SegmentDockEdge } from "../../lib/workspaceLayout";
import { usePointerDrag } from "../../lib/usePointerDrag";
import { Icon } from "../common/Icon";

// SynthV/OpenUTAU-style vertical split: the track arrangement (DawView) on top, and ONE per-segment editor
// docked as a RESIZABLE bottom panel — the node workflow editor (audioClip segment) OR the ② vocal
// piano-roll editor (notes segment). They are mutually exclusive (the app store opens one and closes the
// other), so a single divider + clamp serves whichever is open; each keeps its OWN persisted height. The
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
  const [dragPreview, setDragPreview] = useState<ReturnType<typeof dragSegmentDock> | null>(null);
  const dragRef = useRef<{ startY: number; startH: number; result: typeof dragPreview; segmentId: string } | null>(null);

  const isVocal = vocalSegmentId != null;
  const segmentId = vocalSegmentId ?? workflowSegmentId;
  const panelOpen = segmentId != null;
  const editorPane = isVocal ? "vocal" : "workflow";

  // Close a docked editor if its segment vanishes out from under it (deleting it / its track / a load).
  useEffect(() => {
    if (workflowSegmentId && !tracks.some((t) => t.segments.some((s) => s.id === workflowSegmentId))) closeWorkflow();
    if (vocalSegmentId && !tracks.some((t) => t.segments.some((s) => s.id === vocalSegmentId))) closeVocalEditor();
  }, [tracks, workflowSegmentId, vocalSegmentId, closeWorkflow, closeVocalEditor]);

  useEffect(() => {
    dragRef.current = null;
    setDragPreview(null);
    if (!segmentId) setEdge(null);
  }, [segmentId]);

  // Double-opening a clip from the timeline should show its editor even when the dock is parked below it.
  useEffect(() => {
    if (edge === "bottom" && activePane === editorPane) setEdge(null);
  }, [edge, activePane, editorPane]);

  // Measure the split container so we can CLAMP the rendered panel height to what fits, WITHOUT mutating
  // the stored preference (see the earlier one-way-ratchet fix).
  useEffect(() => {
    const el = splitRef.current;
    if (!el) return;
    const measure = () => setSplitH(el.clientHeight);
    measure();
    const ob = new ResizeObserver(measure);
    ob.observe(el);
    return () => ob.disconnect();
  }, []);

  const dock = segmentDockHeight(splitH, initialHeight[editorPane], share[editorPane]);
  const visibleEdge = !panelOpen ? null : dragPreview ? dragPreview.edge : edge;
  const fullEditor = visibleEdge === "top";
  const collapsed = visibleEdge === "bottom";
  const editorHeight = fullEditor ? dock.full : collapsed ? 0 : Math.min(dragPreview?.height ?? dock.height, dock.full);
  const commitPosition = ({ edge: next, height }: ReturnType<typeof dragSegmentDock>) => {
    setEdge(next);
    if (next) setActivePane(next === "top" ? editorPane : "timeline");
    else if (dock.full && height > 0 && height < dock.full) {
      const ratio = height / dock.full;
      setShare(prev => ({ ...prev, [editorPane]: ratio }));
      saveSetting(isVocal ? "utai.vocalPanelShare" : "utai.workflowPanelShare", ratio);
    }
  };

  const onDividerDown = usePointerDrag<HTMLDivElement>({
    start: (e) => {
      if (!segmentId || !dock.full) return false;
      dragRef.current = { startY: e.clientY, startH: editorHeight, result: null, segmentId };
    },
    move: (e) => {
      const d = dragRef.current;
      if (!d || d.segmentId !== segmentId) return;
      const next = dragSegmentDock(dock.full, d.startH - (e.clientY - d.startY), d.result ? d.result.edge : edge);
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

  return (
    <div className="daw-workspace" data-empty={!tracks.length} inert={!active}>
      <Toolbar />
      <div className={`daw-split pane-${activePane}${panelOpen ? " panel-open" : ""}${fullEditor ? " editor-snapped" : collapsed ? " editor-collapsed" : ""}`} ref={splitRef}
        style={{ "--dock-divider-height": `${SEGMENT_DOCK_DIVIDER}px` } as CSSProperties}>
        <DawView active={active} />
        {panelOpen && (
          <>
            <div className="workflow-divider-bar">
              <div className="workflow-divider" tabIndex={0} role="separator" aria-orientation="horizontal"
                aria-controls="daw-segment-editor" aria-label={t("mobile.resizeEditor")} title={t("mobile.resizeEditorHint")}
                aria-description={t("mobile.resizeEditorHint")}
                aria-valuemin={0} aria-valuemax={dock.full} aria-valuenow={Math.round(editorHeight)}
                aria-valuetext={fullEditor ? t("mobile.editorFullscreen") : collapsed ? t("mobile.editorCollapsed") : undefined}
                onPointerDown={onDividerDown}
                onKeyDown={e => {
                  if (!["ArrowUp", "ArrowDown", "Home", "End"].includes(e.key)) return;
                  e.preventDefault();
                  e.stopPropagation();
                  if (dragRef.current || !dock.full) return;
                  if (e.key === "End") commitPosition({ edge: "top", height: dock.full });
                  else if (e.key === "Home") commitPosition({ edge: "bottom", height: 0 });
                  else if ((e.key === "ArrowDown" && edge === "top") || (e.key === "ArrowUp" && edge === "bottom")) {
                    setEdge(null);
                    setActivePane(editorPane);
                  } else commitPosition(dragSegmentDock(dock.full, editorHeight + (e.key === "ArrowUp" ? 24 : -24), edge));
                }} />
              <button type="button" className="dock-close" aria-label={t("mobile.closeEditor")} title={t("mobile.closeEditor")}
                onClick={isVocal ? closeVocalEditor : closeWorkflow}><Icon name="close" size={14} /></button>
            </div>
            {/* Remount on part switch so each editor gets that part's view/undo/save scope. */}
            {isVocal ? (
              <VocalEditor key={vocalSegmentId} segmentId={vocalSegmentId!} style={{ height: editorHeight }} maximized={fullEditor}
                onToggleMaximized={() => fullEditor ? setEdge(null) : commitPosition({ edge: "top", height: dock.full })} />
            ) : (
              <WorkflowEditor key={workflowSegmentId} segmentId={workflowSegmentId!} style={{ height: editorHeight }} />
            )}
          </>
        )}
      </div>
    </div>
  );
}
