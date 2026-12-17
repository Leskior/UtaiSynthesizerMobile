import { useState } from "react";
import { useAppStore } from "../../store/app";
import { routeUndo, routeRedo, useHistoryStore } from "../../store/history";
import { useWorkspaceStore } from "../../store/workspace";
import { useStudioLabels } from "../../i18n/studio";
import { useTranslation } from "react-i18next";
import { ContextMenu } from "./ContextMenu";
import { saveProjectFile } from "../../lib/project/projectFile";
import { ExportAudioDialog } from "./ExportAudioDialog";
import { ExportScoreDialog } from "./ExportScoreDialog";
import { ActionSheet } from "./ActionSheet";
import { Icon } from "./Icon";
import { ProjectMenuContent, type ProjectMenu } from "./ProjectMenu";
import "./Titlebar.css";

export function Titlebar({ menu }: { menu: ProjectMenu }) {
  const { t } = useTranslation();
  const { name, dirty, trackCount, appVersion, fileItems, getEditItems, helpItems,
    exportAudioOpen, setExportAudioOpen, exportScoreOpen, setExportScoreOpen } = menu;
  const [projectMenuOpen, setProjectMenuOpen] = useState(false);
  const labels = useStudioLabels();
  const view = useWorkspaceStore(s => s.view);
  const canUndo = useHistoryStore(s => s.canUndo);
  const canRedo = useHistoryStore(s => s.canRedo);
  const { toggleModelManager, modelManagerOpen, toggleLogViewer, logViewerOpen, toggleSettings, settingsOpen } = useAppStore();
  // The Edit menu's enablement is read via routeCanUndo/routeCanRedo when the menu opens (opening it
  // sets editMenu → re-render), so it reflects whichever stack is active (the workflow editor's
  // modal-local stack while open, else the timeline) without a live subscription.
  const [editMenu, setEditMenu] = useState<{ x: number; y: number } | null>(null);
  const [fileMenu, setFileMenu] = useState<{ x: number; y: number } | null>(null);
  const [helpMenu, setHelpMenu] = useState<{ x: number; y: number } | null>(null);

  const inProject = (view === "arrange" || view === "editor") && !modelManagerOpen && !settingsOpen && !logViewerOpen;
  const scoped = useAppStore(s => s.activePane === "workflow");
  return (
    <header className="titlebar">
      <div className="mobile-project-header">
        <div className="mobile-brand" aria-hidden="true">U<span>TAI</span><i />{appVersion && <small className="brand-version">v{appVersion}</small>}</div>
        {inProject ? <>
          <button className="mobile-project-name" aria-haspopup="dialog" aria-expanded={projectMenuOpen} onClick={() => setProjectMenuOpen(true)}>
            <span><b>{name || t("untitled")}</b>{dirty && <i className="dirty-dot" />}<Icon name="down" size={14} /></span>
            <small>{t(dirty ? "mobile.unsaved" : "mobile.projectMenu")}</small>
          </button>
          {(trackCount > 0 || canRedo) && <>
            <button className="chrome-icon header-undo" disabled={!scoped && !canUndo} aria-label={t("menu.undo")} onClick={() => routeUndo()}><Icon name="undo" /></button>
            <button className="chrome-icon header-redo" disabled={!scoped && !canRedo} aria-label={t("menu.redo")} onClick={() => routeRedo()}><Icon name="redo" /></button>
          </>}
          {trackCount > 0 && <button className="chrome-icon header-save" aria-label={t("menu.save")} onClick={() => void saveProjectFile()}><Icon name="save" /></button>}
        </> : <span className="studio-location">{modelManagerOpen ? t("mobile.library") : settingsOpen ? t("menu.settings") : logViewerOpen ? t("titlebar.log") : view === "lab" ? labels.labTitle : t("mobile.more")}</span>}
        {inProject && !trackCount && <button className="chrome-icon" aria-label={t("menu.settings")} onClick={toggleSettings}><Icon name="settings" /></button>}
      </div>
      <div className="titlebar-left">
        <span className="titlebar-brand">
          UTAI<span className="titlebar-brand-sub">SYNTHESIZER</span>
          {appVersion && <small className="brand-version">v{appVersion}</small>}
        </span>
        <nav className="titlebar-menu">
          <button
            className="menu-item"
            onClick={(e) => {
              const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
              setFileMenu({ x: r.left, y: r.bottom });
            }}
          >
            {t("menu.file")}
          </button>
          <button
            className="menu-item"
            onClick={(e) => {
              const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
              setEditMenu({ x: r.left, y: r.bottom });
            }}
          >
            {t("menu.edit")}
          </button>
          <button className={`menu-item ${modelManagerOpen ? "active" : ""}`} onClick={toggleModelManager}>{t("titlebar.models")}</button>
          <button className={`menu-item ${settingsOpen ? "active" : ""}`} onClick={toggleSettings}>{t("menu.settings")}</button>
          <button className={`menu-item ${logViewerOpen ? "active" : ""}`} onClick={toggleLogViewer}>{t("titlebar.log")}</button>
          {/* Help/community sits at the END of the app menus — a plain text label (S64d, user: the
              "?" glyph read as vague; the wording is the label). */}
          <button
            className={`menu-item ${helpMenu ? "active" : ""}`}
            onClick={(e) => {
              const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
              setHelpMenu({ x: r.left, y: r.bottom });
            }}
          >
            {t("help.title")}
          </button>
        </nav>
      </div>

      <div className="titlebar-center">
        <span className="project-name">
          {name || t("untitled")}
          {dirty && <span className="dirty-dot" />}
        </span>
      </div>


      {fileMenu && (
        <ContextMenu x={fileMenu.x} y={fileMenu.y} items={fileItems} onClose={() => setFileMenu(null)} />
      )}
      {editMenu && (
        <ContextMenu x={editMenu.x} y={editMenu.y} items={getEditItems()} onClose={() => setEditMenu(null)} />
      )}
      {helpMenu && (
        <ContextMenu x={helpMenu.x} y={helpMenu.y} items={helpItems} onClose={() => setHelpMenu(null)} />
      )}
      {exportAudioOpen && <ExportAudioDialog onClose={() => setExportAudioOpen(false)} />}
      {exportScoreOpen && <ExportScoreDialog onClose={() => setExportScoreOpen(false)} />}
      {projectMenuOpen && <ActionSheet title={t("mobile.projectMenu")} onClose={() => setProjectMenuOpen(false)} className="project-menu-sheet">
        <ProjectMenuContent menu={menu} onAction={() => setProjectMenuOpen(false)} />
      </ActionSheet>}
    </header>
  );
}
