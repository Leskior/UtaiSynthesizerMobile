import { useEffect, useState } from "react";
import { getAppVersion } from "../../lib/appVersion";
import { open as openUrl } from "@tauri-apps/plugin-shell";
import { useProjectStore } from "../../store/project";
import { useAppStore } from "../../store/app";
import { routeUndo, routeRedo, routeCanUndo, routeCanRedo } from "../../store/history";
import { useTranslation } from "react-i18next";
import { ContextMenu, type MenuItem } from "./ContextMenu";
import { newProjectFile, openProjectFile, saveProjectFile, saveProjectFileAs } from "../../lib/project/projectFile";
import { importScoreFile } from "../../lib/vocal/import";
import { scoreExportableTracks } from "../../lib/vocal/exportScore";
import { copySelectedSegments, cutSelectedSegments, pasteWithFeedback, clipboardKind } from "../../lib/clipboard";
import { ExportAudioDialog } from "./ExportAudioDialog";
import { ExportScoreDialog } from "./ExportScoreDialog";
import "./Titlebar.css";
import { useWorkspaceStore } from "../../store/workspace";
import { ActionSheet } from "./ActionSheet";
import { Icon } from "./Icon";

// S64 — Help/community links (the "?" titlebar control). External URLs open in the system browser
// via plugin-shell; the project GitHub is also the update source (commands/update.rs).
const HELP_LINKS = {
  qq: "https://qun.qq.com/universal-share/share?ac=1&authKey=3uD5AoM8e50y00vhOYOZsa2VI341dBNfr07S2IK9wraewz0rcFHpSzONYJ9QrTP7&busi_data=eyJncm91cENvZGUiOiIxMDU4MjI3MjEyIiwidG9rZW4iOiJONGpqQ2MzM3h3N3BDMVBMRzZiSUFOU05YWnRnbHBxdTZDUElZYlZOSGN3VnhCaEc5eWludlJBYlltK3hkdlFwIiwidWluIjoiMjc2Njc2NDM1NSJ9&data=VyWCaG06iaMLBFcfEx_fjE2Tme2X7YvJsUIUjJ51zk6XymaED6Z6TEC_zOvAdm9q2MbzbYbpuO4ukQHZ1GBHLw&svctype=4&tempid=h5_group_info",
  discord: "https://discord.com/invite/p3fGh942fJ",
  score2convec: "https://github.com/yasoukyoku/Score2ConVec",
  repo: "https://github.com/Leskior/UtaiSynthesizerMobile",
} as const;

// S169 — the User Guide is per-locale (three separate documents, not one translated page).
// Same GitHub blob targets the website's own guide buttons point at; i18n.language is exactly
// "zh" | "en" | "ja" (src/i18n/index.ts), en is the fallback for anything unexpected.
const GUIDE_URLS = {
  zh: "https://github.com/Leskior/UtaiSynthesizerMobile/blob/main/docs/user-guide.zh-CN.md",
  en: "https://github.com/Leskior/UtaiSynthesizerMobile/blob/main/docs/user-guide.en.md",
  ja: "https://github.com/Leskior/UtaiSynthesizerMobile/blob/main/docs/user-guide.ja.md",
} as const;
const guideUrl = (lang: string): string =>
  lang === "zh" || lang === "ja" ? GUIDE_URLS[lang] : GUIDE_URLS.en;

export function Titlebar() {
  const moreOpen = useWorkspaceStore(s => s.moreOpen);
  const setMoreOpen = useWorkspaceStore(s => s.setMoreOpen);
  const [menuPage, setMenuPage] = useState<"project" | "edit" | "help">("project");
  const { t, i18n } = useTranslation();
  const { name, dirty } = useProjectStore();
  const trackCount = useProjectStore((s) => s.tracks.length);
  const { toggleModelManager, modelManagerOpen, toggleLogViewer, logViewerOpen, toggleSettings, settingsOpen } = useAppStore();
  // The Edit menu's enablement is read via routeCanUndo/routeCanRedo when the menu opens (opening it
  // sets editMenu → re-render), so it reflects whichever stack is active (the workflow editor's
  // modal-local stack while open, else the timeline) without a live subscription.
  const [editMenu, setEditMenu] = useState<{ x: number; y: number } | null>(null);
  const [fileMenu, setFileMenu] = useState<{ x: number; y: number } | null>(null);
  const [helpMenu, setHelpMenu] = useState<{ x: number; y: number } | null>(null);
  const [exportAudioOpen, setExportAudioOpen] = useState(false);
  const [exportScoreOpen, setExportScoreOpen] = useState(false);
  const [appVersion, setAppVersion] = useState("");
  useEffect(() => { void getAppVersion().then(setAppVersion).catch(() => {}); }, []);

  // S169 order (user-decided): guide, homepage, Score2ConVec, QQ, Discord — the version row
  // stays the permanent first entry.
  const helpItems: MenuItem[] = [
    { label: `UtaiSynthesizer ${appVersion ? `v${appVersion}` : ""}`.trim(), disabled: true, onClick: () => {} },
    { label: t("help.guide"), onClick: () => void openUrl(guideUrl(i18n.language)).catch(() => {}) },
    { label: t("help.repo"), onClick: () => void openUrl(HELP_LINKS.repo).catch(() => {}) },
    { label: t("help.score2convec"), onClick: () => void openUrl(HELP_LINKS.score2convec).catch(() => {}) },
    { label: t("help.qq"), onClick: () => void openUrl(HELP_LINKS.qq).catch(() => {}) },
    { label: t("help.discord"), onClick: () => void openUrl(HELP_LINKS.discord).catch(() => {}) },
  ];


  const fileItems: MenuItem[] = [
    { label: t("menu.new"), shortcut: "Ctrl+N", onClick: () => void newProjectFile() },
    { label: t("menu.open"), shortcut: "Ctrl+O", onClick: () => void openProjectFile() },
    { label: t("menu.save"), shortcut: "Ctrl+S", disabled: trackCount === 0, onClick: () => void saveProjectFile() },
    { label: t("menu.saveAs"), shortcut: "Ctrl+Shift+S", disabled: trackCount === 0, onClick: () => void saveProjectFileAs() },
    { label: t("menu.import"), onClick: () => void importScoreFile() },
    // S63 export entries. Enablement is read lazily on menu open (the same pattern as the clipboard
    // items below): audio needs any track at all, score needs ≥1 vocal track with notes — via THE
    // same predicate the dialog lists tracks with (scoreExportableTracks), so they can't disagree.
    { label: t("menu.exportAudio"), disabled: trackCount === 0, onClick: () => setExportAudioOpen(true) },
    {
      label: t("menu.exportScore"),
      disabled: scoreExportableTracks(useProjectStore.getState().tracks).length === 0,
      onClick: () => setExportScoreOpen(true),
    },
  ];

  // Clipboard entries act on the ARRANGEMENT selection (the vocal editor owns note copy/paste via its
  // own Ctrl+C/V while focused) — so they enable only while the timeline pane is active. Read lazily on
  // menu open, same as undo/redo enablement above.
  const timelineActive = useAppStore.getState().activePane === "timeline";
  const hasSelection = useAppStore.getState().selectedSegments.length > 0 || useAppStore.getState().selectedSegment !== null;
  const editItems: MenuItem[] = [
    {
      label: t("menu.undo"),
      shortcut: "Ctrl+Z",
      disabled: !routeCanUndo(),
      onClick: () => routeUndo(),
    },
    {
      label: t("menu.redo"),
      shortcut: "Ctrl+Y",
      disabled: !routeCanRedo(),
      onClick: () => routeRedo(),
    },
    {
      label: t("menu.copy"),
      shortcut: "Ctrl+C",
      disabled: !timelineActive || !hasSelection,
      onClick: () => { copySelectedSegments(); },
    },
    {
      label: t("menu.cut"),
      shortcut: "Ctrl+X",
      disabled: !timelineActive || !hasSelection,
      onClick: () => { cutSelectedSegments(); },
    },
    {
      label: t("menu.paste"),
      shortcut: "Ctrl+V",
      disabled: !timelineActive || clipboardKind() === null,
      onClick: () => pasteWithFeedback(),
    },
  ];

  return (
    <header className="titlebar">
      <div className="mobile-project-header">
        <button className="mobile-brand" aria-label={t("mobile.projectMenu")} onClick={() => { setMenuPage("project"); setMoreOpen(true); }}>U<span>TAI</span><i />{appVersion && <small className="brand-version">v{appVersion}</small>}</button>
        <button className="mobile-project-name" onClick={() => { setMenuPage("project"); setMoreOpen(true); }}>
          <span>{name || t("untitled")}{dirty && <i className="dirty-dot" />}</span>
          <small>{t(dirty ? "mobile.unsaved" : "mobile.studio")}</small>
        </button>
        <button className="chrome-icon header-undo" aria-label={t("menu.undo")} onClick={() => routeUndo()}><Icon name="undo" /></button>
        <button className="chrome-icon header-save" disabled={trackCount === 0} aria-label={t("menu.save")} onClick={() => void saveProjectFile()}><Icon name="save" /></button>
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
        <ContextMenu x={editMenu.x} y={editMenu.y} items={editItems} onClose={() => setEditMenu(null)} />
      )}
      {helpMenu && (
        <ContextMenu x={helpMenu.x} y={helpMenu.y} items={helpItems} onClose={() => setHelpMenu(null)} />
      )}
      {exportAudioOpen && <ExportAudioDialog onClose={() => setExportAudioOpen(false)} />}
      {exportScoreOpen && <ExportScoreDialog onClose={() => setExportScoreOpen(false)} />}
      {moreOpen && <ActionSheet title={t("mobile.projectMenu")} onClose={() => setMoreOpen(false)} className="project-menu-sheet">
        <div className="sheet-project-summary"><span className="mono">UTAI / STUDIO</span><strong>{name || t("untitled")}</strong><small>{t("mobile.trackCount", { count: trackCount })} · {t(dirty ? "mobile.unsaved" : "mobile.studio")}</small></div>
        <div className="sheet-tabs">{(["project", "edit", "help"] as const).map(page => <button key={page} className={menuPage === page ? "active" : ""} onClick={() => setMenuPage(page)}>{t(page === "project" ? "menu.file" : page === "edit" ? "menu.edit" : "help.title")}</button>)}</div>
        <div className="sheet-menu-items">{(menuPage === "project" ? fileItems : menuPage === "edit" ? editItems : helpItems).map((item, i) => <button key={i} disabled={item.disabled} onClick={() => { setMoreOpen(false); item.onClick(); }}><span>{item.label}</span><Icon name="chevron" size={16} /></button>)}</div>
        <div className="sheet-utilities">
          <button onClick={() => { setMoreOpen(false); useAppStore.setState({ settingsOpen: true, modelManagerOpen: false, logViewerOpen: false }); }}><Icon name="settings" />{t("menu.settings")}</button>
          <button onClick={() => { setMoreOpen(false); useAppStore.setState({ logViewerOpen: true, settingsOpen: false, modelManagerOpen: false }); }}><Icon name="log" />{t("titlebar.log")}</button>
        </div>
      </ActionSheet>}
    </header>
  );
}
