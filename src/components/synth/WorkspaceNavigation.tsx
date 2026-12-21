import { useTranslation } from "react-i18next";
import { useWorkspaceStore, type WorkspaceView } from "../../store/workspace";
import { useAppStore } from "../../store/app";
import { Icon } from "../common/Icon";
import { useStudioLabels } from "../../i18n/studio";
import { useWorkspaceLayout } from "../../lib/useWorkspaceLayout";
import { SelectionTrack } from "../common/SelectionTrack";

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
  };
  const current = models ? "library" : settings || logs ? "more" : view;
  const pages = ["arrange", "library", "lab", "more"] as const;
  return <nav className="workspace-nav" aria-label={t("mobile.workspaces")}>
    <SelectionTrack key={navigation} className="studio-tabs" count={pages.length} active={pages.indexOf(current)} axis={navigation === "bottom" ? "x" : "y"}>
      {pages.map(page => <button key={page} data-tab={page} className={current === page ? "active" : ""}
        aria-current={current === page ? "page" : undefined}
        onClick={() => page === "library" ? useAppStore.setState({ modelManagerOpen: true, settingsOpen: false, logViewerOpen: false }) : go(page)}>
        <Icon name={page} size={21} /><span>{page === "lab" ? labels.lab : t(`mobile.${page}`)}</span>
      </button>)}
    </SelectionTrack>
  </nav>;
}
