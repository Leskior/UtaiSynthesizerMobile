import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { invoke } from "../../lib/invoke";
import { backendErrorMessage } from "../../lib/backendError";
import { mobileTrainStageKey, type JobSnapshot } from "./mobileLabAdapter";
import type { labCopy } from "./labCopy";

type Step = { step: number; generatorLoss: number; discriminatorLoss: number; batchMs: number; updateMs: number };
type Performance = {
  sampledAtMs: number; processCpuMs: number | null;
  memoryTotalKib: number | null; memoryUsedKib: number | null; processRssKib: number | null;
  allowedCpus: string | null; availableThreads: number | null; processThreads: number | null;
  cores: Array<{ id: number; currentKhz: number | null; maxKhz: number | null }>;
};
type Details = { job: JobSnapshot; history: Step[]; performance: Performance };

export function sampledBusyCores(before: Pick<Performance, "sampledAtMs" | "processCpuMs"> | undefined, now: Pick<Performance, "sampledAtMs" | "processCpuMs">): number | null {
  if (before?.processCpuMs == null || now.processCpuMs == null || now.sampledAtMs <= before.sampledAtMs || now.processCpuMs < before.processCpuMs) return null;
  return (now.processCpuMs - before.processCpuMs) / (now.sampledAtMs - before.sampledAtMs);
}

function lossValue(value: number) { return new Intl.NumberFormat(undefined, { maximumSignificantDigits: 5 }).format(value); }
function gib(kib: number | null | undefined) { return kib == null ? "—" : `${(kib / 1048576).toFixed(2)} GiB`; }
function mhz(khz: number | null) { return khz == null ? "—" : `${(khz / 1000).toFixed(0)} MHz`; }

function LossCurve({ history, field, label, variant }: { history: Step[]; field: "generatorLoss" | "discriminatorLoss"; label: string; variant: string }) {
  const lo = Math.min(...history.map((point) => point[field]));
  const hi = Math.max(...history.map((point) => point[field]));
  const first = history[0]!;
  const last = history[history.length - 1]!;
  const lastValue = last[field];
  const x = (step: number) => 10 + 340 * (step - first.step) / Math.max(1, last.step - first.step);
  const y = (value: number) => hi === lo ? 44 : 72 - 56 * (value - lo) / (hi - lo);
  const points = history.map((point) => `${x(point.step)},${y(point[field])}`).join(" ");
  return <figure className={`vl-loss-curve ${variant}`}>
    <figcaption><strong>{label}</strong><span className="mono">{lossValue(lastValue)}</span></figcaption>
    <div className="vl-curve-plot">
      <div className="vl-curve-axis mono" aria-hidden="true"><span>{lossValue(hi)}</span>{hi !== lo && <span>{lossValue(lo)}</span>}</div>
      <svg viewBox="0 0 360 88" preserveAspectRatio="none" role="img" aria-label={`${label}: ${lossValue(lastValue)}`}>
        {[16, 44, 72].map((row) => <line key={row} x1="10" y1={row} x2="350" y2={row} className="vl-curve-grid" />)}
        {first.step !== last.step && <polyline fill="none" points={points} stroke="currentColor" strokeWidth="2" vectorEffect="non-scaling-stroke" />}
        <circle cx={x(last.step)} cy={y(lastValue)} r="3.5" fill="currentColor" />
      </svg>
    </div>
    <div className="vl-curve-steps mono" aria-hidden="true"><span>#{first.step}</span><span>#{last.step}</span></div>
  </figure>;
}

export function MobileTrainingDetails({ initial, copy, onClose }: { initial: JobSnapshot; copy: ReturnType<typeof labCopy>; onClose: () => void }) {
  const close = useRef<HTMLButtonElement>(null);
  const [details, setDetails] = useState<Details | null>(null);
  const [busyCores, setBusyCores] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const latest = useRef<Performance | undefined>(undefined);

  useEffect(() => {
    const previous = document.activeElement;
    close.current?.focus();
    return () => { if (previous instanceof HTMLElement) previous.focus(); };
  }, []);
  useEffect(() => {
    let live = true;
    let timer = 0;
    async function refresh() {
      try {
        const next = await invoke<Details>("get_rvc_mobile_training_details", { jobId: initial.jobId });
        if (!live) return;
        setBusyCores(sampledBusyCores(latest.current, next.performance));
        latest.current = next.performance;
        setDetails(next);
        setError(null);
      } catch (failure) {
        if (live) setError(backendErrorMessage(failure) ?? copy.detailUnavailable);
      } finally {
        if (live) timer = window.setTimeout(() => void refresh(), 1500);
      }
    }
    void refresh();
    return () => { live = false; window.clearTimeout(timer); };
  }, [initial.jobId, copy.detailUnavailable]);

  const job = details?.job ?? initial;
  const history = details?.history ?? [];
  const perf = details?.performance;
  const last = history[history.length - 1];
  const recent = history.slice(-8);
  const averageMs = recent.length > 0 ? recent.reduce((sum, point) => sum + point.batchMs + point.updateMs, 0) / recent.length : 0;
  const stageKey = mobileTrainStageKey(job.stage);
  const status = job.state === "ready" ? copy.mobileDone : job.state === "failed" ? copy.mobileTrainingError
    : job.state === "cancelled" ? copy.mobileStopped : job.state === "paused" ? copy.paused
    : stageKey ? copy.mobileTrainingStages[stageKey] : copy.mobileStartingTrain;
  const memoryUsed = perf?.memoryUsedKib;
  const memoryTotal = perf?.memoryTotalKib;
  return createPortal(<section className="vl-monitor" role="dialog" aria-modal="true" aria-labelledby="vl-monitor-title" onKeyDown={(event) => {
    if (event.key === "Escape") onClose();
    if (event.key === "Tab") { event.preventDefault(); close.current?.focus(); }
  }}>
    <header className="vl-monitor-header">
      <div><h1 id="vl-monitor-title">{copy.detailTitle}</h1><p>{job.trainingOptions?.name ?? "RVC v2"}</p></div>
      <button ref={close} onClick={onClose} aria-label={copy.detailClose} title={copy.detailClose}>×</button>
    </header>
    <div className="vl-monitor-body">
      {error && <p className="vl-error" role="alert">{error}</p>}
      <section className="vl-monitor-card">
        <div className="vl-status"><h2>{copy.mobileProgress}</h2><span>{status}</span></div>
        <progress aria-label={copy.mobileProgress} value={job.completed} max={Math.max(1, job.total)} />
        <p className="mono">{copy.mobileSteps(job.completed, job.total)}{job.total > 0 ? ` · ${(100 * job.completed / job.total).toFixed(1)}%` : ""}</p>
        <dl className="vl-monitor-metrics">
          <div><dt>{copy.detailSpeed}</dt><dd>{averageMs > 0 ? copy.detailPerMin(60000 / averageMs) : "—"}</dd></div>
          <div><dt>{copy.detailLastBatch}</dt><dd>{last ? `${(last.batchMs / 1000).toFixed(2)} s` : "—"}</dd></div>
          <div><dt>{copy.detailLastStep}</dt><dd>{last ? `${(last.updateMs / 1000).toFixed(2)} s` : "—"}</dd></div>
        </dl>
      </section>
      <section className="vl-monitor-card">
        <h2>{copy.detailLoss}</h2>
        {history.length ? <>
          <p>{copy.detailHistory(history.length)}</p>
          <LossCurve history={history} field="generatorLoss" label={copy.detailLossG} variant="vl-loss-g" />
          <LossCurve history={history} field="discriminatorLoss" label={copy.detailLossD} variant="vl-loss-d" />
        </> : <p>{copy.detailNoSteps}</p>}
      </section>
      <section className="vl-monitor-card">
        <h2>{copy.detailPerformance}</h2>
        <div className="vl-status"><span>{copy.detailMemory}</span><strong className="mono">{gib(memoryUsed)} / {gib(memoryTotal)}</strong></div>
        {memoryUsed != null && memoryTotal != null && memoryTotal > 0 && <progress aria-label={copy.detailMemory} value={memoryUsed} max={memoryTotal} />}
        <dl className="vl-monitor-metrics">
          <div><dt>{copy.detailRss}</dt><dd>{gib(perf?.processRssKib)}</dd></div>
          <div><dt>{copy.detailCpu}</dt><dd>{busyCores === null ? "—" : `${(busyCores * 100).toFixed(0)}%`}</dd></div>
          <div><dt>{copy.detailThreads}</dt><dd>{perf?.processThreads ?? "—"}</dd></div>
          <div><dt>{copy.detailAllowed}</dt><dd>{perf?.allowedCpus ?? "—"}</dd></div>
          <div><dt>{copy.detailCores}</dt><dd>{perf?.availableThreads ?? "—"}</dd></div>
        </dl>
        <p>{copy.detailCpuNote}</p>
        {!!perf?.cores.some((core) => core.currentKhz != null || core.maxKhz != null) && <ul className="vl-core-clocks" aria-label={copy.detailCoreClocks}>
          {perf.cores.map((core) => <li key={core.id}><span>CPU {core.id}</span><span className="mono">{mhz(core.currentKhz)} / {mhz(core.maxKhz)}</span></li>)}
        </ul>}
      </section>
    </div>
  </section>, document.body);
}
