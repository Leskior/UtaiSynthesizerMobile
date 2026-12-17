import { useTranslation } from "react-i18next";
import { useStudioLabels } from "../../i18n/studio";
import { useWorkspaceStore } from "../../store/workspace";
import { useAppStore } from "../../store/app";
import { Icon } from "./Icon";
import type { ProjectMenu } from "./ProjectMenu";

export function StudioTools({ menu }: { menu: ProjectMenu }) {
  const { t } = useTranslation();
  const labels = useStudioLabels();
  const [version, ...help] = menu.helpItems;
  return <div className="more-workspace-content studio-tools-page">
    <h1 id="more-workspace-title">{labels.tools}</h1>
    <div className="tool-links">
      <button onClick={() => useAppStore.getState().toggleSettings()}><Icon name="settings" />{t("menu.settings")}</button>
      <button onClick={() => useAppStore.getState().toggleLogViewer()}><Icon name="log" />{t("titlebar.log")}</button>
    </div>
    <button className="lab-link" onClick={() => useWorkspaceStore.getState().setView("lab")}>
      <Icon name="lab" size={28} /><span>{labels.labTitle}<small>{labels.labHint}</small></span><Icon name="chevron" size={16} />
    </button>
    <h2>{labels.learn}</h2>
    <div className="sheet-menu-items">{help.map(item => <button key={item.label} onClick={() => item.onClick()}>
      {item.label}<Icon name="chevron" size={16} />
    </button>)}</div>
    <small className="mono">{version?.label}</small>
  </div>;
}
