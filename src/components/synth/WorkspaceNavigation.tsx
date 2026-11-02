import { useTranslation } from "react-i18next";
import { useWorkspaceStore } from "../../store/workspace";
import { useAppStore } from "../../store/app";
import { Icon } from "../common/Icon";
import { openSegmentEditor } from "../../lib/workspaceActions";

export function WorkspaceNavigation() {
  const { t } = useTranslation();
  const { view, setView, setMoreOpen, moreOpen } = useWorkspaceStore();
  const models = useAppStore(s => s.modelManagerOpen);
  const settings = useAppStore(s => s.settingsOpen);
  const logs = useAppStore(s => s.logViewerOpen);
  const go = (target: "arrange" | "editor") => {
    useAppStore.setState({ modelManagerOpen: false, settingsOpen: false, logViewerOpen: false });
    setMoreOpen(false);
    setView(target);
    const app = useAppStore.getState();
    if (target === "arrange") app.setActivePane("timeline");
    else if (app.vocalSegmentId || app.workflowSegmentId) app.setActivePane(app.vocalSegmentId ? "vocal" : "workflow");
    else if (app.selectedSegment) openSegmentEditor(app.selectedSegment.trackId, app.selectedSegment.segmentId);
  };
  const overlay = models || settings || logs || moreOpen;
  return <nav className="workspace-nav" aria-label={t("mobile.workspaces")}>
    <span className="workspace-rail-mark" aria-hidden="true">U<span>•</span></span>
    <button className={!overlay && view === "arrange" ? "active" : ""} aria-current={!overlay && view === "arrange" ? "page" : undefined} onClick={() => go("arrange")}><Icon name="arrange" /><span>{t("mobile.arrange")}</span></button>
    <button className={!overlay && view === "editor" ? "active" : ""} aria-current={!overlay && view === "editor" ? "page" : undefined} onClick={() => go("editor")}><Icon name="editor" /><span>{t("mobile.editor")}</span></button>
    <button className={models ? "active" : ""} aria-current={models ? "page" : undefined} onClick={() => { setMoreOpen(false); useAppStore.setState({ modelManagerOpen: !models, settingsOpen: false, logViewerOpen: false }); }}><Icon name="library" /><span>{t("mobile.library")}</span></button>
    <button className={moreOpen || settings || logs ? "active" : ""} aria-expanded={moreOpen} onClick={() => setMoreOpen(!moreOpen)}><Icon name="more" /><span>{t("mobile.more")}</span></button>
  </nav>;
}
