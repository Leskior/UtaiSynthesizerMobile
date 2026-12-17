import { useTranslation } from "react-i18next";
import { useWorkspaceStore, type WorkspaceView } from "../../store/workspace";
import { useAppStore } from "../../store/app";
import { Icon } from "../common/Icon";
import { openSegmentEditor } from "../../lib/workspaceActions";
import { useStudioLabels } from "../../i18n/studio";
import { useWorkspaceLayout } from "../../lib/useWorkspaceLayout";
import type { CSSProperties } from "react";

export function WorkspaceNavigation() {
  const { t } = useTranslation();
  const labels = useStudioLabels();
  const { navigation } = useWorkspaceLayout();
  const { view, setView } = useWorkspaceStore();
  const models = useAppStore(s => s.modelManagerOpen);
  const settings = useAppStore(s => s.settingsOpen);
  const logs = useAppStore(s => s.logViewerOpen);
  const go = (target: WorkspaceView) => {
    useAppStore.setState({ modelManagerOpen: false, settingsOpen: false, logViewerOpen: false });
    setView(target);
    const app = useAppStore.getState();
    if (target === "arrange") app.setActivePane("timeline");
    else if (target === "editor") {
      const part = app.selectedSegment;
      const open = app.vocalSegmentId ?? app.workflowSegmentId;
      if (part && part.segmentId !== open) openSegmentEditor(part.trackId, part.segmentId);
      else if (open) app.setActivePane(app.vocalSegmentId ? "vocal" : "workflow");
    }
  };
  const current = models ? "library" : settings || logs ? "more" : view;
  const pages = ["arrange", "editor", "library", "lab", "more"] as const;
  return <nav className="workspace-nav" aria-label={t("mobile.workspaces")}>
    <div key={navigation} className="studio-tabs" style={{ "--tab": pages.indexOf(current) } as CSSProperties}>
      <i aria-hidden="true" />
      {pages.map(page => <button key={page} data-tab={page} className={current === page ? "active" : ""}
        aria-current={current === page ? "page" : undefined}
        onClick={() => page === "library" ? useAppStore.setState({ modelManagerOpen: true, settingsOpen: false, logViewerOpen: false }) : go(page)}>
        <Icon name={page} size={21} /><span>{page === "lab" ? labels.lab : t(`mobile.${page}`)}</span>
      </button>)}
    </div>
  </nav>;
}
