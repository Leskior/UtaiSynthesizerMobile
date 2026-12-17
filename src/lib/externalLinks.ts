import { invoke } from "./invoke";
import i18n from "../i18n";
import { useAppStore } from "../store/app";

/** Use Android ACTION_VIEW for both community links and release downloads. */
export async function openExternalUrl(url: string): Promise<void> {
  const parsed = new URL(url);
  if ((parsed.protocol !== "https:" && parsed.protocol !== "http:") || !parsed.hostname) {
    throw new Error("Only absolute HTTP(S) links are supported");
  }
  // Keep the original signed/query URL intact. The IPC wrapper records native failures.
  await invoke("android_open_external_url", { url });
}

/** Menu actions close their sheet immediately; report native failures in the main UI. */
export async function openHelpLink(url: string): Promise<void> {
  try {
    await openExternalUrl(url);
  } catch {
    useAppStore.getState().showToast(i18n.t("help.openFailed"), "error");
  }
}
