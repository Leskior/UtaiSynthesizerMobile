import { useEffect } from "react";
import { useAppStore } from "./store/app";
import { invoke } from "./lib/invoke";
import i18n from "./i18n";
import { installHistory, routeUndo, routeRedo } from "./store/history";
import { newProjectFile, openProjectFile, saveProjectFile, saveProjectFileAs, restoreAutosave } from "./lib/project/projectFile";
import { installAutosave, clearAutosave, readAutosave, setRecoveryPending } from "./lib/project/autosave";
import { installOovWatch } from "./lib/vocal/oovWatch";
import { ensureDictionarySig } from "./lib/vocal/vocalRender";
import { Titlebar } from "./components/common/Titlebar";
import { useProjectMenu } from "./components/common/ProjectMenu";
import { StudioTools } from "./components/common/StudioTools";
import { VoiceLab } from "./components/lab/VoiceLab";
import { useWorkspaceStore } from "./store/workspace";
import { DawWorkflowSplit } from "./components/synth/DawWorkflowSplit";
import { MsstModelManager } from "./components/models/MsstModelManager";
import { LogViewer } from "./components/common/LogViewer";
import { Settings } from "./components/common/Settings";
import { ToastContainer } from "./components/common/Toast";
import { HistoryBanner } from "./components/common/HistoryBanner";
import { VocalRenderProgress } from "./components/common/VocalRenderProgress";
import { ConfirmDialog } from "./components/common/ConfirmDialog";
import { MissingModelsDialog } from "./components/common/MissingModelsDialog";
import { RenderLinkWatcher } from "./components/workflow/RenderLinkWatcher";
import { AutoTuneWatcher } from "./components/synth/AutoTuneWatcher";
import { runStartupComponentCheck, runBundledIntegrityCheck, startupComponentCheckEnabled } from "./lib/startupCheck";
import { backendErrorMessage } from "./lib/backendError";
import "./App.css";
import { useWorkspaceLayout } from "./lib/useWorkspaceLayout";
import { WorkspaceNavigation } from "./components/synth/WorkspaceNavigation";
import "./styles/adaptive.css";
import { runAppUpdateCheck } from "./lib/appUpdate";

export function App() {
  const layout = useWorkspaceLayout();
  const menu = useProjectMenu();
  const view = useWorkspaceStore(s => s.view);
  const { modelManagerOpen, toggleModelManager, logViewerOpen, toggleLogViewer, settingsOpen, toggleSettings } = useAppStore();
  const page = modelManagerOpen ? "library" : settingsOpen || logViewerOpen ? "utility" : view;

  // Install the undo/redo auto-capture subscription (cleanup unsubscribes — HMR-safe).
  useEffect(() => installHistory(), []);

  useEffect(() => {
    const controller = new AbortController();
    // Start after initial rendering; a resume from background is not a new launch.
    const timer = setTimeout(() => { void runAppUpdateCheck(true, controller.signal); }, 6500);
    return () => { clearTimeout(timer); controller.abort(); };
  }, []);

  // Autosave the document (debounced) for crash recovery — cleanup unsubscribes (HMR-safe).
  useEffect(() => installAutosave(), []);

  // ② S58 OOV validation watcher (debounced Rust validate_lyrics → red notes / segment badge / track
  // warning) — cleanup unsubscribes (HMR-safe).
  useEffect(() => installOovWatch(), []);

  // On startup, offer to recover an autosave left by an unclean exit (crash / kill / closing the process).
  useEffect(() => {
    void (async () => {
      const env = await readAutosave();
      if (!env) return;
      setRecoveryPending(true); // don't let an autosave write (e.g. an OS file-drop) clobber the slot
      const choice = await useAppStore.getState().showConfirm({
        title: i18n.t("project.recoverTitle"),
        body: i18n.t("project.recoverBody"),
        buttons: [
          { id: "discard", label: i18n.t("project.discard"), kind: "danger" },
          { id: "recover", label: i18n.t("project.recover"), kind: "primary" },
        ],
      });
      setRecoveryPending(false);
      if (choice === "recover") void restoreAutosave(env);
      else await clearAutosave(); // discard OR dismiss — the single recovery slot can't be deferred
    })();
  }, []);

  // S64 portability: the configured data dir was missing at startup and Rust recovered (recreated
  // empty / fell back to the default) — surface it, or the empty model library reads as data loss.
  // Details + the paths live persistently in Settings → Storage; the toast is the attention hook.
  useEffect(() => {
    void invoke<{ fell_back: boolean } | null>("get_data_dir_issue")
      .then((issue) => {
        if (issue) useAppStore.getState().showToast(i18n.t("startup.dataDirIssue"), "error");
      })
      .catch(() => {});
  }, []);

  // ⛔S170: config.json could not be read at startup — the bytes were moved aside and this session
  // is running on defaults. NOT the same as "no config": the device preference AND `data_dir` live
  // in that file, so an install whose data root was moved looks EMPTY until it is restored. The
  // backup path rides along as the detail. Localized through the ONE backend-error table (Rust
  // ships a CODE, never a sentence) rather than a second startup.* string saying the same thing.
  useEffect(() => {
    void invoke<{ code: string; backup: string; detail: string } | null>("get_config_issue")
      .then((issue) => {
        if (!issue) return;
        const msg = backendErrorMessage(`${issue.code}: ${issue.backup || issue.detail}`);
        if (msg) useAppStore.getState().showToast(msg, "error");
      })
      .catch(() => {});
  }, []);

  // S101: pull the dictionary-content fingerprint into the bake signature as early as possible.
  // Rust has already refreshed the data root's dictionaries synchronously in setup(), so this reads
  // a settled value. `ensureDictionarySig` is idempotent and never rejects; until it resolves,
  // isVocalDirty deliberately reports "not dirty" rather than compare against a placeholder.
  useEffect(() => {
    void ensureDictionarySig();
  }, []);

  // Check bundled resources and offer missing inference assets after recovery dialogs settle.
  useEffect(() => {
    let disposed = false;
    void (async () => {
      await new Promise((r) => setTimeout(r, 6000));
      for (
        let i = 0;
        i < 120 && !disposed && (useAppStore.getState().confirm);
        i++
      ) {
        await new Promise((r) => setTimeout(r, 1000));
      }
      if (disposed || useAppStore.getState().confirm) return;
      // S68c: install-integrity first, and OUTSIDE the component-check master switch — that
      // switch is a permanent opt-out of the download nagging (compNever); integrity has its
      // own per-version mute and must re-arm after every update even for opted-out users.
      try {
        await runBundledIntegrityCheck();
      } catch {
        /* never block startup on this check */
      }
      if (disposed || !startupComponentCheckEnabled()) return;
      try {
        await runStartupComponentCheck();
      } catch {
        /* never block startup on this check */
      }
    })();
    return () => {
      disposed = true;
    };
  }, []);

  useEffect(() => {
    const block = (e: KeyboardEvent) => {
      if (e.ctrlKey && e.shiftKey && e.key === "C") {
        e.preventDefault();
      }
      // A lone Alt press activates the Windows window/system menu and steals keyboard focus from the
      // WebView (after which Space pops the restore/minimize/close menu and the app feels frozen).
      // We only use Alt as a wheel modifier (vertical zoom), so suppress its default menu activation.
      if (e.key === "Alt") {
        e.preventDefault();
      }
      // Suppress browser-CHROME accelerator keys that leak through the WebView (Find / Find-next / Print /
      // View-source / Downloads / Reload / Zoom / Caret-browsing / history Back-Forward) — no place in a
      // desktop-app window. preventDefault ONLY (no stopPropagation), so the app's own keydown handlers
      // still receive the event and app shortcuts keep working; only the browser's default is cancelled.
      // DevTools (F12 / Ctrl+Shift+I) is deliberately LEFT alone so it stays usable in dev. Ctrl+S/O/N and
      // the editor's Ctrl+A/C/X/V/D + Ctrl+Z/Y are app-owned (handled elsewhere) and NOT blocked here.
      {
        const bk = e.key.toLowerCase();
        const mod = e.ctrlKey || e.metaKey;
        if (
          (mod && !e.altKey && ["f", "g", "p", "u", "j", "r"].includes(bk)) || // find/find-next/print/view-source/downloads/reload
          (mod && ["+", "-", "=", "0"].includes(e.key)) || // browser zoom
          e.key === "F3" || e.key === "F5" || e.key === "F7" || // find / reload / caret-browsing
          (e.altKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) // history back/forward
        ) {
          e.preventDefault();
        }
      }
      // Undo / Redo. Skip while typing in a field (so Ctrl+Z reaches the input's own text undo).
      // Routes to the workflow editor's modal-local history when it's open, else the timeline.
      const el = e.target as HTMLElement | null;
      const editable =
        !!el && (el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.tagName === "SELECT" || el.isContentEditable);
      if (e.ctrlKey || e.metaKey) {
        const k = e.key.toLowerCase();
        if (k === "z" && !e.shiftKey) {
          if (editable) return; // let the focused input do its own text-undo
          e.preventDefault();
          routeUndo();
        } else if (k === "y" || (k === "z" && e.shiftKey)) {
          if (editable) return;
          e.preventDefault();
          routeRedo();
        } else if (k === "s") {
          // Save / Open / New are global app actions — fire regardless of focus. Blur first so an
          // in-progress inline rename / BPM edit commits before the save.
          e.preventDefault();
          (document.activeElement as HTMLElement | null)?.blur?.();
          if (e.shiftKey) void saveProjectFileAs();
          else void saveProjectFile();
        } else if (k === "o" && !e.shiftKey) {
          e.preventDefault();
          void openProjectFile();
        } else if (k === "n" && !e.shiftKey) {
          e.preventDefault();
          void newProjectFile();
        }
      }
    };
    // Kill Chromium's middle-click autoscroll (the round anchor + drift) — a browser artifact in a native
    // DAW window. preventDefault on the button-1 mousedown suppresses it app-wide.
    const noMiddleAutoscroll = (e: MouseEvent) => { if (e.button === 1) e.preventDefault(); };
    document.addEventListener("keydown", block);
    document.addEventListener("mousedown", noMiddleAutoscroll);
    return () => {
      document.removeEventListener("keydown", block);
      document.removeEventListener("mousedown", noMiddleAutoscroll);
    };
  }, []);

  return (
    <div className="app-shell" data-layout={layout.size} data-orientation={layout.portrait ? "portrait" : "landscape"} data-navigation={layout.navigation}
      data-page={page}>
      <Titlebar menu={menu} />
      <div className="app-content">
        <DawWorkflowSplit active={page === "arrange"} />
        <div className="lab-page" hidden={view !== "lab" || logViewerOpen || settingsOpen || modelManagerOpen}>
          <VoiceLab />
        </div>
        {view === "more" && <section className="more-workspace" aria-labelledby="more-workspace-title"
          hidden={logViewerOpen || settingsOpen || modelManagerOpen}>
          <StudioTools menu={menu} />
        </section>}
        {logViewerOpen && <LogViewer onClose={toggleLogViewer} />}
        {settingsOpen && <Settings onClose={toggleSettings} />}
        {modelManagerOpen && <MsstModelManager onClose={toggleModelManager} />}
      </div>
      <WorkspaceNavigation />
      <ToastContainer />
      <HistoryBanner />
      <VocalRenderProgress />
      <ConfirmDialog />
      <MissingModelsDialog />
      <RenderLinkWatcher />
      <AutoTuneWatcher />
    </div>
  );
}
