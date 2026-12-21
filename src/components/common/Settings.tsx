import { useCallback, useEffect, useState } from "react";
import { useSettingsLabels } from "../../i18n/studio";
import { invoke } from "../../lib/invoke";
import { getAppVersion } from "../../lib/appVersion";
import { useTranslation } from "react-i18next";
import { useAppStore } from "../../store/app";
import { useProjectStore } from "../../store/project";
import { useAudioStore } from "../../store/audio";
import { useWorkflowStore } from "../../store/workflow";
import { useVoiceModelStore } from "../../store/voice-models";
import { useMsstModelStore } from "../../store/msst-models";
import { stretchedArtifactPaths, stretchInFlight } from "../../lib/audio/stretchCache";
import { clipboardReferencedPaths } from "../../lib/clipboard";
import { historyReferencedAudioPaths } from "../../store/history";
import { backendErrorMessage } from "../../lib/backendError";
import { fmtSize } from "../../lib/constants";
import { useFloatingPanel } from "../../lib/useFloatingPanel";
import { startupComponentCheckEnabled, setStartupComponentCheckEnabled } from "../../lib/startupCheck";
import { PanelResizeHandles } from "./PanelResizeHandles";
import { AssetPackPanel } from "./AssetPackPanel";
import { InferenceSettings } from "./InferenceSettings";
import { SelectionTrack } from "./SelectionTrack";
import "./Settings.css";
import { runAppUpdateCheck, startupUpdateCheckEnabled, setStartupUpdateCheckEnabled } from "../../lib/appUpdate";

interface StorageReport { data_dir: string; cache_bytes: number; models_bytes: number; msst_bytes: number; logs_bytes: number; dictionaries_bytes: number }

function collectProtectedPaths(): string[] {
  const prot = new Set<string>();
  for (const t of useProjectStore.getState().tracks) {
    for (const s of t.segments) {
      if (s.content.type === "audioClip") prot.add(s.content.sourcePath);
      for (const o of s.processedOutputs ?? []) prot.add(o.audioPath);
    }
  }
  for (const [p, info] of Object.entries(useAudioStore.getState().audioFiles)) {
    prot.add(p);
    if (info.playbackPath) prot.add(info.playbackPath);
  }
  for (const perSeg of Object.values(useWorkflowStore.getState().nodeOutputs)) {
    for (const paths of Object.values(perSeg)) {
      for (const pp of paths) if (pp) prot.add(pp);
    }
  }
  // Stretched artifacts the session has already resolved: the stretchCache memo would keep
  // serving a deleted path (no existence re-check) → stretched clips dead until restart.
  for (const p of stretchedArtifactPaths()) prot.add(p);
  // UNDO/REDO snapshots + the arrangement clipboard also hold live references (audit S61 MAJOR):
  // deleting a cut/deleted segment's stem lets a later paste/undo stamp a bake "valid" over a
  // missing file — permanently silent false-clean. Protect everything they can resurrect.
  for (const p of historyReferencedAudioPaths()) prot.add(p);
  for (const p of clipboardReferencedPaths()) prot.add(p);
  return [...prot];
}

export function Settings({ onClose }: { onClose: () => void }) {
  const [category, setCategory] = useState(0);
  const categories = useSettingsLabels();
  const { t, i18n } = useTranslation();
  const { style, startDrag, startResize } = useFloatingPanel({
    storageKey: "utai.settingsRect", initial: () => ({ x: 20, y: 60, w: Math.min(380, window.innerWidth - 40), h: Math.round(window.innerHeight * 0.78) }), minW: 280, minH: 280,
  });
  const [version, setVersion] = useState("");
  const [storage, setStorage] = useState<StorageReport | null>(null);
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  const [startupCheck, setStartupCheck] = useState(startupComponentCheckEnabled);
  const [autoUpdate, setAutoUpdate] = useState(startupUpdateCheckEnabled);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const mirror = useMsstModelStore((s) => s.mirror);
  const setMirror = useMsstModelStore((s) => s.setMirror);
  const ghMirror = useMsstModelStore((s) => s.ghMirror);
  const setGhMirror = useMsstModelStore((s) => s.setGhMirror);
  const ghPresets = useMsstModelStore((s) => s.ghPresets);
  const isPlaying = useAudioStore((s) => s.isPlaying);
  const decoding = useAudioStore((s) => s.loadingPaths.length > 0);
  const rendering = useAppStore((s) => s.vocalRenderActive || Object.keys(s.midiExtracting).length > 0);
  const working = useWorkflowStore((s) => Object.values(s.executions).some((e) => e.status === "running"));
  const rangeTesting = useVoiceModelStore((s) => Object.keys(s.rangeTesting).length > 0);
  const blocked = isPlaying || decoding || rendering || working || rangeTesting;
  const refresh = useCallback(async () => {
    const report = await invoke<StorageReport>("get_storage_report");
    setStorage(report);
  }, []);
  useEffect(() => {
    void getAppVersion().then(setVersion).catch(() => {});
    void refresh().catch((e) => setMessage(String(e)));
    void useMsstModelStore.getState().refreshGhPresets();
  }, [refresh]);
  const run = async (fn: () => Promise<unknown>) => {
    setBusy(true); setMessage("");
    try { await fn(); await refresh(); }
    catch (e) { setMessage(backendErrorMessage(e) ?? String(e)); }
    finally { setBusy(false); }
  };
  const clean = (command: string) => run(async () => {
    const choice = await useAppStore.getState().showConfirm({
      title: t("android.cleanup"), body: t("android.cleanupConfirm"),
      buttons: [{ id: "cancel", label: t("common.cancel") }, { id: "ok", label: t("common.ok"), kind: "primary" }],
    });
    if (choice !== "ok") return;
    if (stretchInFlight()) throw new Error("CLEANUP_BUSY");
    const freed = command === "cleanup_render_cache"
      ? await invoke<number>("cleanup_render_cache", { protected: collectProtectedPaths() })
      : await invoke<number>("cleanup_logs");
    setMessage(`${t("android.freed")} ${fmtSize(freed)}`);
  });
  return <aside className="settings-panel" style={style}>
    <div className="panel-header" onPointerDown={startDrag}><span className="panel-title">{t("menu.settings")}</span><button className="panel-close" aria-label={t("common.close")} onClick={onClose}>×</button></div>
    <PanelResizeHandles start={startResize} />
    <SelectionTrack className="settings-categories" active={category} count={categories.length} label={t("menu.settings")}>
      {categories.map((title,index) => <button key={index} aria-pressed={category === index} onClick={e => {
        setCategory(index);
        e.currentTarget.closest('.settings-panel')?.querySelector('.settings-content')?.scrollTo(0,0);
      }}><span>{title}</span></button>)}
    </SelectionTrack>
    <div className="settings-content">
      <div hidden={category !== 0}>
      <section className="settings-section">
        <h3 className="settings-section-title">UtaiSynthesizerMobile {version && `v${version}`}</h3>
        <select aria-label={t("android.language")} value={i18n.language} onChange={(e) => void i18n.changeLanguage(e.target.value)}>
          <option value="zh">简体中文</option><option value="en">English</option><option value="ja">日本語</option>
        </select>
        <p className="settings-note">{t("android.inference")}</p>
        <p className="settings-note">{t("android.models")}</p>
      </section>
      <section className="settings-section" style={{ marginTop: 16 }}>
        <h3 className="settings-section-title">{t("androidUpdate.title")}</h3>
        <label><input type="checkbox" checked={autoUpdate} onChange={(e) => { setAutoUpdate(e.target.checked); setStartupUpdateCheckEnabled(e.target.checked); }} /> {t("androidUpdate.automatic")}</label>
        <p className="settings-note">{t("androidUpdate.source")}</p>
        <button disabled={checkingUpdate} onClick={() => {
          setCheckingUpdate(true);
          void runAppUpdateCheck().finally(() => setCheckingUpdate(false));
        }}>{t(checkingUpdate ? "androidUpdate.checking" : "androidUpdate.check")}</button>
      </section>
      </div>
      <div hidden={category !== 1}>
      <section className="settings-section">
        <h3 className="settings-section-title">{t("android.downloadSource")}</h3>
        <select value={mirror.type} onChange={(e) => setMirror({ ...mirror, type: e.target.value as typeof mirror.type })}>
          <option value="huggingface">Hugging Face</option><option value="hf-mirror">hf-mirror.com</option><option value="custom">{t("android.custom")}</option>
        </select>
        {mirror.type === "custom" && <input value={mirror.customUrl} placeholder="https://..." onChange={(e) => setMirror({ ...mirror, customUrl: e.target.value })} />}
        <label>GitHub</label>
        <select value={ghMirror.type} onChange={(e) => setGhMirror({ ...ghMirror, type: e.target.value as typeof ghMirror.type })}>
          <option value="direct">github.com</option><option value="preset">{t("android.mirror")}</option><option value="custom">{t("android.custom")}</option>
        </select>
        {ghMirror.type === "preset" && <select value={ghMirror.presetId ?? ghPresets[0]?.id} onChange={(e) => setGhMirror({ ...ghMirror, presetId: e.target.value })}>{ghPresets.map((p) => <option key={p.id} value={p.id}>{p.id}</option>)}</select>}
        {ghMirror.type === "custom" && <input value={ghMirror.customUrl} placeholder="https://..." onChange={(e) => setGhMirror({ ...ghMirror, customUrl: e.target.value })} />}
      </section>
      <section className="settings-section" style={{ marginTop: 16 }}>
        <h3 className="settings-section-title">{t("android.assets")}</h3>
        <label><input type="checkbox" checked={startupCheck} onChange={(e) => { setStartupCheck(e.target.checked); setStartupComponentCheckEnabled(e.target.checked); }} /> {t("android.checkAssets")}</label>
        <AssetPackPanel />
      </section>
      </div>
      <div hidden={category !== 2}><InferenceSettings blocked={blocked || busy} /></div>
      <section hidden={category !== 3} className="settings-section">
        <h3 className="settings-section-title">{t("android.storageTitle")}</h3>
        <p className="settings-note">{t("android.storage")}</p>
        <span className="selectable" style={{ wordBreak: "break-all", fontSize: 11 }}>{storage?.data_dir}</span>
        {storage && <p className="settings-note">{t("android.storageUsage", { models: fmtSize(storage.models_bytes + storage.msst_bytes), cache: fmtSize(storage.cache_bytes), logs: fmtSize(storage.logs_bytes) })}</p>}
        <button disabled={busy || blocked} onClick={() => void clean("cleanup_render_cache")}>{t("android.cleanCache")}</button>
        <button disabled={busy || blocked} onClick={() => void clean("cleanup_logs")}>{t("android.cleanLogs")}</button>
      </section>
      {category === 3 && message && <p role="status" className="settings-note">{message}</p>}
    </div>
  </aside>;
}
