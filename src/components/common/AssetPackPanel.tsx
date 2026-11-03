import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { invoke } from "../../lib/invoke";
import { useMsstModelStore } from "../../store/msst-models";
import { hfBaseForMirror } from "../../lib/models/msst-catalog";
import { backendErrorMessage } from "../../lib/backendError";
import { fmtSize } from "../../lib/constants";
import { assetFileState, assetPercent, terminalAssetStage, type AssetProgress, type AssetStatus } from "../../lib/assetProgress";
import { AUTOTUNE_RETRY_EVENT } from "../../lib/autoTuneFailure";

export function AssetPackPanel() {
  const { t } = useTranslation();
  const [packs, setPacks] = useState<AssetStatus[]>([]);
  const [error, setError] = useState("");
  const [pending, setPending] = useState(false);
  const mirror = useMsstModelStore((s) => s.mirror);
  const refresh = useCallback(async () => {
    const status = await invoke<AssetStatus[]>("asset_pack_status");
    setPacks(status);
  }, []);
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    // Subscribe before querying so opening Settings during a download loses no completion event.
    void listen<AssetProgress>("asset-pack-progress", ({ payload: progress }) => {
      if (disposed) return;
      setPacks((prev) => prev.map((p) => p.id === progress.pack
        ? { ...p, progress, downloading: !terminalAssetStage(progress.stage) } : p));
      if (terminalAssetStage(progress.stage) || progress.stage === "file-done") {
        void refresh().catch((e) => setError(String(e)));
      }
    }).then((stop) => {
      if (disposed) { stop(); return; }
      unlisten = stop;
      void refresh().catch((e) => setError(String(e)));
    }).catch((e) => setError(String(e)));
    return () => { disposed = true; unlisten?.(); };
  }, [refresh]);
  const active = packs.some((p) => p.downloading);
  useEffect(() => {
    if (!active) return;
    // Metadata only: keep file rows in sync without scanning storage on each byte event.
    const timer = setInterval(() => void refresh().catch(() => {}), 1500);
    return () => clearInterval(timer);
  }, [active, refresh]);
  async function start(id: string) {
    setError(""); setPending(true);
    try { await invoke("download_asset_pack", { id, hfBase: hfBaseForMirror(mirror) }); }
    catch (e) { setError(backendErrorMessage(e) ?? String(e)); }
    finally { setPending(false); void refresh().catch(() => {}); }
  }
  return <div className="asset-packs">
    {packs.map((pack) => {
      const bytes = pack.downloading && pack.progress ? pack.progress.downloaded
        : pack.files.reduce((sum, f) => sum + f.downloaded, 0);
      const percent = assetPercent(bytes, pack.totalBytes);
      return <div className="asset-pack" key={pack.id}>
        <strong>{t(`assetDownloads.${pack.id}`)}</strong>
        <p className="settings-note">{t("assetDownloads.count", { done: pack.fileCount - pack.missing, total: pack.fileCount })}</p>
        <progress max={100} value={percent} aria-label={t(`assetDownloads.${pack.id}`)} />
        <div className="asset-pack-bytes">{percent.toFixed(1)}% · {fmtSize(bytes)} / {fmtSize(pack.totalBytes)}</div>
        {pack.downloading && <p role="status" className="settings-note">{t(`assetDownloads.${pack.progress?.stage === "verifying" ? "verifying" : "download"}`)} · {pack.progress?.file}</p>}
        {!pack.downloading && pack.progress?.stage === "cancelled" && <p className="settings-note">{t("assetDownloads.paused")}</p>}
        {!pack.downloading && pack.progress?.stage === "failed" && <p role="alert" className="settings-note">{backendErrorMessage(pack.progress.error) ?? pack.progress.error}</p>}
        <button disabled={pending || active || pack.missing === 0} onClick={() => void start(pack.id)}>{t("android.download")}</button>
        {pack.id === "aux-autotune" && pack.missing === 0 && <button onClick={() => window.dispatchEvent(new Event(AUTOTUNE_RETRY_EVENT))}>{t("assetDownloads.retryTuning")}</button>}
        {pack.downloading && <button onClick={() => void invoke("cancel_asset_pack_download").catch((e) => setError(String(e)))}>{t("common.cancel")}</button>}
        <details open={pack.downloading || undefined}>
          <summary>{t("assetDownloads.files")}</summary>
          <ul>{pack.files.map((file) => <li key={file.file}>
            <span className="asset-file-name">{file.file.split("/").pop()}</span>
            <span className={`asset-file-state ${file.installed ? "installed" : ""}`}>{t(`assetDownloads.${assetFileState(file, pack)}`)}</span>
            <span className="asset-file-size">{fmtSize(file.downloaded)} / {fmtSize(file.size)}</span>
          </li>)}</ul>
        </details>
      </div>;
    })}
    {error && <p role="alert" className="settings-note">{error}</p>}
  </div>;
}
