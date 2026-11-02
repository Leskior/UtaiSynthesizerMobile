// Android startup integrity and inference-asset checks. No Python runtime or desktop updater.
import { invoke } from "./invoke";
import { getVersion } from "@tauri-apps/api/app";
import i18n from "../i18n";
import { loadSetting, saveSetting } from "./settings";
import { hfBaseForMirror } from "./models/msst-catalog";
import { useAppStore } from "../store/app";
import { useMsstModelStore } from "../store/msst-models";

const KEY = "utai.startupComponentCheck";

export function startupComponentCheckEnabled(): boolean {
  return loadSetting(KEY, true);
}

export function setStartupComponentCheckEnabled(v: boolean): void {
  saveSetting(KEY, v);
}

interface AssetPackStatus {
  id: string;
  missing: number;
  downloading: boolean;
}



interface BundledIntegrity {
  missing: string[];
  ort_fallback: boolean;
}

/** Check bundled assets once per version, independently of download prompts. */
export async function runBundledIntegrityCheck(): Promise<void> {
  const report = await invoke<BundledIntegrity>("bundled_integrity_report").catch(
    () => ({ missing: [], ort_fallback: false }) as BundledIntegrity,
  );
  if (report.missing.length === 0 && !report.ort_fallback) return;
  const version = await getVersion().catch(() => "?");
  if (loadSetting("utai.bundledCheckMuted", "") === version) return;

  const lines = report.missing.slice(0, 8).map((p) => `· ${p}`);
  if (report.missing.length > 8) lines.push(`· … +${report.missing.length - 8}`);
  if (report.ort_fallback) lines.push(`· ${i18n.t("startup.integrityOrt")}`);
  const c = await useAppStore.getState().showConfirm({
    title: i18n.t("startup.integrityTitle"),
    body: `${i18n.t("startup.integrityBody")}\n${lines.join("\n")}\n\n${i18n.t("startup.integrityHint")}`,
    buttons: [
      { id: "mute", label: i18n.t("startup.integrityMute") },
      { id: "ok", label: i18n.t("common.ok"), kind: "primary" },
    ],
  });
  if (c === "mute") saveSetting("utai.bundledCheckMuted", version);
}

/** Offer missing inference assets when no other dialog is open. */
export async function runStartupComponentCheck(): Promise<void> {
  const packs = await invoke<AssetPackStatus[]>("asset_pack_status");
  const aux = packs.find((p) => p.id === "aux-inference");
  if (!aux || aux.missing === 0 || aux.downloading) return;
  const c = await useAppStore.getState().showConfirm({
    title: i18n.t("startup.compTitle"), body: i18n.t("startup.compAux"),
    buttons: [
      { id: "never", label: i18n.t("startup.compNever") },
      { id: "later", label: i18n.t("startup.compLater") },
      { id: "dl", label: i18n.t("startup.compDl"), kind: "primary" },
    ],
  });
  if (c === "never") setStartupComponentCheckEnabled(false);
  if (c !== "dl") return;
  if (!useAppStore.getState().settingsOpen) useAppStore.getState().toggleSettings();
  const hfBase = hfBaseForMirror(useMsstModelStore.getState().mirror);
  try { await invoke("download_asset_pack", { id: "aux-inference", hfBase }); }
  catch (e) { useAppStore.getState().showToast(String(e), "error"); }
}
