import { openExternalUrl } from "./externalLinks";
import i18n from "../i18n";
import { useAppStore } from "../store/app";
import { useMsstModelStore } from "../store/msst-models";
import { applyGhMirror, ghTrustedRoutes } from "./models/msst-catalog";
import { invoke } from "./invoke";
import { loadSetting, saveSetting } from "./settings";

const KEY = "utai.startupUpdateCheck";
export const startupUpdateCheckEnabled = (): boolean => loadSetting(KEY, true);
export const setStartupUpdateCheckEnabled = (enabled: boolean): void => saveSetting(KEY, enabled);
interface UpdateInfo { version: string; releaseUrl: string; downloadUrl: string }
let activeCheck: Promise<void> | null = null;

// Never replace recovery, file, asset or project dialogs with a background update prompt.
async function waitForDialogSlot(signal?: AbortSignal): Promise<boolean> {
  while (useAppStore.getState().confirm && !signal?.aborted) {
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  return !signal?.aborted;
}

/** One check per launch, plus explicit checks in Settings. Concurrent calls share one prompt. */
export function runAppUpdateCheck(automatic = false, signal?: AbortSignal): Promise<void> {
  if (automatic && (!startupUpdateCheckEnabled() || signal?.aborted)) return Promise.resolve();
  if (activeCheck) return activeCheck;
  activeCheck = (async () => {
    try {
      const { ghMirror, ghPresets } = useMsstModelStore.getState();
      const update = await invoke<UpdateInfo | null>("check_android_update", {
        ghRoutes: ghTrustedRoutes(ghMirror, ghPresets),
      });
      if (signal?.aborted || (automatic && !startupUpdateCheckEnabled())) return;
      if (!update) {
        if (!automatic) useAppStore.getState().showToast(i18n.t("androidUpdate.upToDate"), "success");
        return;
      }
      if (!await waitForDialogSlot(signal)) return;
      const choice = await useAppStore.getState().showConfirm({
        title: i18n.t("androidUpdate.available", { version: update.version }),
        body: i18n.t("androidUpdate.body"),
        buttons: [
          { id: "later", label: i18n.t("androidUpdate.later") },
          { id: "download", label: i18n.t("androidUpdate.download"), kind: "primary" },
        ],
      });
      if (choice === "download") {
        const source = useMsstModelStore.getState();
        await openExternalUrl(applyGhMirror(update.downloadUrl, source.ghMirror, source.ghPresets));
      }
    } catch {
      // invoke logs network failures; background checks stay quiet when offline.
      if (!automatic && !signal?.aborted) useAppStore.getState().showToast(i18n.t("androidUpdate.failed"), "error");
    }
  })().finally(() => { activeCheck = null; });
  return activeCheck;
}
