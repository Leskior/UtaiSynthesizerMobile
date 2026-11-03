import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "../../lib/invoke";
import { useAppStore } from "../../store/app";
import { useVocalRenderStore } from "../../store/vocal-render";
import { backendErrorMessage } from "../../lib/backendError";
import "./VocalRenderProgress.css";

export function VocalRenderProgress() {
  const { t } = useTranslation();
  const current = useVocalRenderStore((s) => s.current);
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (!current) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [current?.requestId]);
  if (!current) return null;
  const seconds = Math.max(0, Math.floor((now - current.startedAt) / 1000));
  const elapsed = `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
  const stage = current.cancelling ? t("renderProgress.cancelling") : t(`renderProgress.${current.stage}`);
  const cancel = async () => {
    const id = current.requestId;
    useVocalRenderStore.getState().cancel(id);
    try { await invoke("cancel_voice"); }
    catch (error) {
      useAppStore.getState().showToast(backendErrorMessage(String(error)) ?? String(error), "error");
    }
  };
  return (
    <section className="vocal-render-progress" aria-label={t("renderProgress.title")}>
      <div className="vrp-body">
        <div className="vrp-heading"><strong>{current.pass > 1 ? t("renderProgress.repair", { current: current.pass - 1 }) : t("renderProgress.title")}</strong><span className="vrp-track">{current.trackName}</span><time>{elapsed}</time></div>
        <div className="vrp-status" role="status" aria-live="polite">
          <span>{stage}{current.chunk > 0 && current.chunks > 0 ? ` · ${t("renderProgress.chunk", { current: current.chunk, total: current.chunks })}` : ""}</span>
          <span>{current.progress === null ? "…" : t("renderProgress.percent", { percent: Math.floor(current.progress * 100) })}</span>
        </div>
        <div className={`vrp-meter ${current.progress === null ? "indeterminate" : ""}`} role="progressbar" aria-label={t("renderProgress.title")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={current.progress === null ? undefined : Math.floor(current.progress * 100)} aria-valuetext={stage}>
          <div className="vrp-fill" style={{ width: current.progress === null ? "35%" : `${current.progress * 100}%` }} /><div className="vrp-activity" />
        </div>
      </div>
      <button type="button" disabled={current.cancelling} onClick={() => void cancel()}>{t(current.cancelling ? "renderProgress.stopping" : "renderProgress.cancel")}</button>
    </section>
  );
}
