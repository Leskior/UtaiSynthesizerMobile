import { useEffect, useState } from "react";
import { getAppVersion } from "../../lib/appVersion";
import { openHelpLink } from "../../lib/externalLinks";
import { useProjectStore } from "../../store/project";
import { useAppStore } from "../../store/app";
import { routeUndo, routeRedo, routeCanUndo, routeCanRedo } from "../../store/history";
import { useTranslation } from "react-i18next";
import { newProjectFile, openProjectFile, saveProjectFile, saveProjectFileAs } from "../../lib/project/projectFile";
import { importScoreFile } from "../../lib/vocal/import";
import { scoreExportableTracks } from "../../lib/vocal/exportScore";
import { copySelectedSegments, cutSelectedSegments, pasteWithFeedback, clipboardKind } from "../../lib/clipboard";
import { Icon } from "./Icon";
import { SelectionTrack } from "./SelectionTrack";
import type { MenuItem } from "./ContextMenu";

// Help/community URLs are handed to Android's default browser or associated app.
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

export function useProjectMenu() {
  const { t, i18n } = useTranslation();
  const name = useProjectStore(s => s.name);
  const dirty = useProjectStore(s => s.dirty);
  const tracks = useProjectStore(s => s.tracks);
  const trackCount = tracks.length;
  const [exportAudioOpen, setExportAudioOpen] = useState(false);
  const [exportScoreOpen, setExportScoreOpen] = useState(false);
  const [appVersion, setAppVersion] = useState("");
  useEffect(() => { void getAppVersion().then(setAppVersion).catch(() => {}); }, []);

  // S169 order (user-decided): guide, homepage, Score2ConVec, QQ, Discord — the version row
  // stays the permanent first entry.
  const helpItems: MenuItem[] = [
    { label: `UtaiSynthesizerMobile ${appVersion ? `v${appVersion}` : ""}`.trim(), disabled: true, onClick: () => {} },
    { label: t("help.guide"), onClick: () => void openHelpLink(guideUrl(i18n.language)) },
    { label: t("help.repo"), onClick: () => void openHelpLink(HELP_LINKS.repo) },
    { label: t("help.score2convec"), onClick: () => void openHelpLink(HELP_LINKS.score2convec) },
    { label: t("help.qq"), onClick: () => void openHelpLink(HELP_LINKS.qq) },
    { label: t("help.discord"), onClick: () => void openHelpLink(HELP_LINKS.discord) },
  ];

  const fileItems: MenuItem[] = [
    { label: t("menu.new"), shortcut: "Ctrl+N", onClick: () => void newProjectFile() },
    { label: t("menu.open"), shortcut: "Ctrl+O", onClick: () => void openProjectFile() },
    { label: t("menu.save"), shortcut: "Ctrl+S", disabled: trackCount === 0, onClick: () => void saveProjectFile() },
    { label: t("menu.saveAs"), shortcut: "Ctrl+Shift+S", disabled: trackCount === 0, onClick: () => void saveProjectFileAs() },
    { label: t("menu.import"), onClick: () => void importScoreFile() },
    // The export dialog and the menu use the same eligibility check for score export.
    { label: t("menu.exportAudio"), disabled: trackCount === 0, onClick: () => setExportAudioOpen(true) },
    {
      label: t("menu.exportScore"),
      disabled: scoreExportableTracks(tracks).length === 0,
      onClick: () => setExportScoreOpen(true),
    },
  ];

  // Clipboard entries act on the ARRANGEMENT selection (the vocal editor owns note copy/paste via its
  // own Ctrl+C/V while focused), so check the active pane when the edit menu renders.
  const getEditItems = (): MenuItem[] => {
    const timelineActive = useAppStore.getState().activePane === "timeline";
    const { selectedSegments, selectedSegment } = useAppStore.getState();
    const hasSelection = selectedSegments.length > 0 || selectedSegment !== null;
    return [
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
  };

  return { name, dirty, trackCount, appVersion, fileItems, getEditItems, helpItems,
    exportAudioOpen, setExportAudioOpen, exportScoreOpen, setExportScoreOpen };
}

export type ProjectMenu = ReturnType<typeof useProjectMenu>;

export function ProjectMenuContent({ menu, onAction }: { menu: ProjectMenu; onAction?: () => void }) {
  const { t } = useTranslation();
  const [page, setPage] = useState<"project" | "edit" | "help">("project");
  const { name, dirty, trackCount, fileItems, getEditItems, helpItems } = menu;
  const pages = [
    { id: "project", label: t("menu.file") },
    { id: "edit", label: t("menu.edit") },
    { id: "help", label: t("help.title") },
  ] as const;
  const items = page === "project" ? fileItems : page === "edit" ? getEditItems() : helpItems;

  const openUtility = (utility: "settings" | "logs") => {
    onAction?.();
    useAppStore.setState({ settingsOpen: utility === "settings", logViewerOpen: utility === "logs", modelManagerOpen: false });
  };

  return <>
    <div className="sheet-project-summary">
      <strong>{name || t("untitled")}</strong>
      <small>{t("mobile.trackCount", { count: trackCount })} · {t(dirty ? "mobile.unsaved" : "mobile.studio")}</small>
    </div>
    <SelectionTrack className="sheet-tabs" active={pages.findIndex(entry => entry.id === page)} count={pages.length}>
      {pages.map(entry => <button key={entry.id}
        aria-pressed={page === entry.id} onClick={() => setPage(entry.id)}><span>{entry.label}</span></button>)}
    </SelectionTrack>
    <div className="sheet-menu-items" key={page}>
      {items.map(item => <button key={item.label} disabled={item.disabled} onClick={() => { onAction?.(); item.onClick(); }}>
        <span>{item.label}</span><Icon name="chevron" size={16} />
      </button>)}
    </div>
    <div className="sheet-utilities">
      <button onClick={() => openUtility("settings")}><Icon name="settings" />{t("menu.settings")}</button>
      <button onClick={() => openUtility("logs")}><Icon name="log" />{t("titlebar.log")}</button>
    </div>
  </>;
}
