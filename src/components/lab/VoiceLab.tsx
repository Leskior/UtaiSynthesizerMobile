import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { backendErrorMessage } from "../../lib/backendError";
import { destFileName, openSources, saveTarget } from "../../lib/fileDialog";
import { invoke } from "../../lib/invoke";
import { hfBaseForMirror } from "../../lib/models/msst-catalog";
import { useMsstModelStore } from "../../store/msst-models";
import { Icon } from "../common/Icon";
import { labCopy } from "./labCopy";
import { MobileTrainingDetails } from "./MobileTrainingDetails";
import { getMobileJob, mobilePrepStageIndex, mobileTrainStageKey, startMobileJob, watchMobileJob, type JobSnapshot } from "./mobileLabAdapter";
import {
  audioFormats, previewAdapter, sampleRates, validate,
  type LabJob, type LabRequest, type PrepOptions, type Source, type TrainingOptions,
} from "./labPreview";
import "./VoiceLab.css";

type Phase = "idle" | "ready" | "done" | LabRequest["kind"];
type MobileTrainingCapabilities = {
  ortVersion: string;
  runtimeTrainingEnabled: boolean;
  preprocessingAvailable: boolean;
  trainingAssetsAvailable?: boolean;
  canTrain: boolean;
  reasonCode?: string;
};
const stageIcons = [
  "M3 12h2m2-5v10m3-13v16m4-16v16m3-13v10m2-5h2",
  "M3 17h4l3-8 3 4 3-8 2 3h3M3 21h18",
  "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z",
  "M3 7l9-4 9 4-9 4zM3 12l9 4 9-4M3 17l9 4 9-4",
  "M5 3h14v18H5zM8 12l3 3 5-6",
];
type DatasetFile = { file: string; bytes: number };

// Static decoration, deliberately separate from the user's audio and progress data.
function WaveMark() {
  return <svg className="vl-wave" viewBox="0 0 244 56" fill="none" aria-hidden="true">
    <path d="M1 10V1h9m224 0h9v9M1 46v9h9m224 0h9v-9" stroke="currentColor" />
    <path d="M1 28h242M61 5v46m61-46v46m61-46v46" stroke="currentColor" opacity=".2" strokeDasharray="2 3" />
    {Array.from({ length: 57 }, (_, i) => {
      const peak = (center: number, spread: number) => Math.exp(-(((i - center) / spread) ** 2));
      const envelope = 13 * peak(12, 5) + 23 * peak(26, 6) + 17 * peak(41, 6);
      const height = 1.2 + envelope * (.55 + .45 * Math.abs(Math.cos(i * 1.31)));
      return <path key={i} d={`M${10 + 4 * i} ${28 - height}v${height * 2}`} strokeWidth="2.5"
        stroke={i >= 36 ? "var(--track-instrument)" : "currentColor"} />;
    })}
  </svg>;
}

function DatasetOutput({ datasetId, copy }: { datasetId: string; copy: ReturnType<typeof labCopy> }) {
  const [files, setFiles] = useState<DatasetFile[] | null>(null);
  const [listStatus, setListStatus] = useState<"idle" | "loading" | "failed">("idle");
  const [limit, setLimit] = useState(80);
  const [exporting, setExporting] = useState(false);
  const [exportStatus, setExportStatus] = useState<{ text: string; error: boolean } | null>(null);

  async function loadFiles() {
    if (files || listStatus === "loading") return;
    setListStatus("loading");
    try {
      setFiles(await invoke<DatasetFile[]>("list_rvc_mobile_dataset_files", { datasetId }));
      setListStatus("idle");
    } catch {
      setListStatus("failed");
    }
  }

  async function exportZip() {
    setExporting(true);
    setExportStatus(null);
    try {
      const dest = await saveTarget({ defaultName: `rvc-${datasetId}.zip`, filters: [{ name: "ZIP", extensions: ["zip"] }] });
      if (!dest) return;
      await invoke<number>("export_rvc_mobile_dataset", { datasetId, dest });
      setExportStatus({ text: copy.mobileDatasetExported, error: false });
    } catch (error) {
      setExportStatus({ text: backendErrorMessage(error) ?? copy.mobileDatasetExportFailed, error: true });
    } finally {
      setExporting(false);
    }
  }

  return <div className="vl-dataset-output">
    <details onToggle={(event) => { if (event.currentTarget.open) void loadFiles(); }}>
      <summary>{copy.mobileDatasetFiles}{files ? ` (${files.length})` : ""}</summary>
      {listStatus === "loading" && <progress aria-label={copy.mobileDatasetFiles} />}
      {listStatus === "failed" && <p className="vl-error" role="alert">{copy.mobileDatasetFilesFailed}</p>}
      {files && <ul>{files.slice(0, limit).map((entry) => <li key={entry.file}>
        <span>{entry.file}</span> <small className="mono">{(entry.bytes / 1024).toFixed(1)} KiB</small>
      </li>)}</ul>}
      {files && files.length > limit && <button onClick={() => setLimit(limit + 80)}>{copy.mobileShowMore}</button>}
    </details>
    <button className="vl-add" disabled={exporting} onClick={() => void exportZip()}>{exporting ? copy.mobileDatasetExporting : copy.mobileDatasetExport}</button>
    {exportStatus && <p className={exportStatus.error ? "vl-error" : "vl-success"} role={exportStatus.error ? "alert" : "status"}>{exportStatus.text}</p>}
  </div>;
}

export function VoiceLab() {
  const { i18n } = useTranslation();
  const copy = labCopy(i18n.resolvedLanguage ?? i18n.language ?? "zh");
  const [sources, setSources] = useState<Source[]>([]);
  const [demo, setDemo] = useState(false);
  const [picking, setPicking] = useState(false);
  const [notice, setNotice] = useState<"skipped" | "duplicateName" | "pickerError" | null>(null);
  const [prep, setPrep] = useState<PrepOptions>({ rate: 40, slice: "3.7" });
  const [training, setTraining] = useState<TrainingOptions>({ name: "Voice_01", epochs: "100", batch: 1, learningRate: "0.0001" });
  const [phase, setPhase] = useState<Phase>("idle");
  const [progress, setProgress] = useState(0);
  const [paused, setPaused] = useState(false);
  const [stopped, setStopped] = useState<LabRequest["kind"] | null>(null);
  const [stage, setStage] = useState(0);
  const [mobileCapabilities, setMobileCapabilities] = useState<MobileTrainingCapabilities | null>(null);
  const [mobileProbeFailed, setMobileProbeFailed] = useState(false);
  const [mobileAssetsReady, setMobileAssetsReady] = useState(false);
  const [mobileAssetsFailed, setMobileAssetsFailed] = useState(false);
  const [trainingAssetsLoading, setTrainingAssetsLoading] = useState(false);
  const [trainingAssetsFailed, setTrainingAssetsFailed] = useState(false);
  const [prepError, setPrepError] = useState<string | null>(null);
  const [trainingError, setTrainingError] = useState<string | null>(null);
  const [jobError, setJobError] = useState<string | null>(null);
  const [nativeState, setNativeState] = useState<string | null>(null);
  const [nativeSnapshot, setNativeSnapshot] = useState<JobSnapshot | null>(null);
  const [detailJob, setDetailJob] = useState<JobSnapshot | null>(null);
  const [datasetId, setDatasetId] = useState<string | null>(null);
  const isNativeApp = "__TAURI_INTERNALS__" in window;
  const [recovering, setRecovering] = useState(isNativeApp);
  const fileInput = useRef<HTMLInputElement>(null);
  const job = useRef<LabJob | null>(null);
  const viewMounted = useRef(false);
  useEffect(() => {
    viewMounted.current = true;
    return () => {
      viewMounted.current = false;
      const current = job.current;
      job.current = null;
      if (current?.detach) current.detach();
      else current?.stop();
    };
  }, []);

  function followMobileJob(initial: JobSnapshot) {
    if (initial.trainingOptions) {
      const { name, epochs, batch, learningRate } = initial.trainingOptions;
      setTraining({ name, epochs: String(epochs), batch, learningRate: String(learningRate) });
    }
    job.current = watchMobileJob(initial, (snapshot) => {
      const kind = snapshot.kind === "training" ? "training" : "preparing";
      setJobError(null);
      setNativeState(snapshot.state);
      setNativeSnapshot(snapshot);
      setPaused(snapshot.state === "paused");
      if (snapshot.datasetId) setDatasetId(snapshot.datasetId);
      if (snapshot.state === "ready") {
        job.current = null;
        setProgress(100);
        setStage(copy.stages.length - 1);
        setPhase(kind === "training" ? "done" : "ready");
      } else if (snapshot.state === "failed" || snapshot.state === "cancelled") {
        job.current = null;
        setPhase(kind === "training" ? "ready" : "idle");
        if (snapshot.state === "cancelled") setStopped(kind);
        else if (kind === "training") setTrainingError(snapshot.errorCode ?? "RVC_MOBILE_TRAINING_FAILED");
        else setPrepError(snapshot.errorCode ?? "RVC_MOBILE_PREPROCESS_FAILED");
      } else {
        setPhase(kind);
        setProgress(snapshot.total > 0 ? Math.min(99, Math.floor(snapshot.completed / snapshot.total * 100)) : 0);
      }
    }, setJobError);
  }

  useEffect(() => {
    if (!isNativeApp) return;
    let mounted = true;
    const refreshCapabilities = () => invoke<MobileTrainingCapabilities>("get_rvc_mobile_capabilities");
    const ensurePack = async (id: string) => {
      let requested = false;
      while (mounted) {
        const status = await invoke<Array<{ id: string; missing: number; downloading: boolean }>>("asset_pack_status");
        const pack = status.find((item) => item.id === id);
        if (!pack) throw new Error("ASSET_PACK_STATUS_MISSING");
        if (pack.missing === 0) return;
        if (status.some((item) => item.downloading)) {
          await new Promise((resolve) => window.setTimeout(resolve, 1500));
          continue;
        }
        if (requested) throw new Error("ASSET_PACK_DOWNLOAD_FAILED");
        const hfBase = hfBaseForMirror(useMsstModelStore.getState().mirror);
        await invoke("download_asset_pack", { id, hfBase });
        requested = true;
        await new Promise((resolve) => window.setTimeout(resolve, 1500));
      }
    };
    void refreshCapabilities()
      .then(async (capabilities) => {
        if (!mounted) return;
        setMobileCapabilities(capabilities);
        let current = capabilities;
        if (!current.preprocessingAvailable) {
          await ensurePack("aux-inference");
          if (!mounted) return;
          current = await refreshCapabilities();
          setMobileCapabilities(current);
        }
        setMobileAssetsReady(current.preprocessingAvailable);
        setMobileAssetsFailed(!current.preprocessingAvailable);
        if (!current.trainingAssetsAvailable && current.runtimeTrainingEnabled
          && (current.ortVersion ?? "").startsWith("1.24.3")) {
          setTrainingAssetsLoading(true);
          setTrainingAssetsFailed(false);
          try {
            await ensurePack("rvc-mobile-training");
            if (!mounted) return;
            current = await refreshCapabilities();
            setMobileCapabilities(current);
            setTrainingAssetsFailed(!current.trainingAssetsAvailable);
          } catch {
            if (mounted) setTrainingAssetsFailed(true);
          } finally {
            if (mounted) setTrainingAssetsLoading(false);
          }
        }
        if (!mounted) return;
      })
      .catch(() => { if (mounted) { setMobileProbeFailed(true); setMobileAssetsFailed(true); } });
    void (async () => {
      const snapshot = await getMobileJob();
      if (!mounted) return;
      if (snapshot && (snapshot.kind === "training" || !["failed", "cancelled"].includes(snapshot.state))) {
        followMobileJob(snapshot);
        return;
      }
      const datasets = await invoke<Array<{ datasetId: string; profileId: string; ready: boolean }>>("list_rvc_mobile_datasets");
      if (!mounted) return;
      const latest = datasets.find((dataset) => dataset.ready && dataset.profileId === "rvc-v2-40k-768");
      if (!latest) return;
      setDatasetId(latest.datasetId);
      setProgress(100);
      setStage(copy.stages.length - 1);
      setPhase("ready");
    })().catch(() => { if (mounted) setJobError("RVC_MOBILE_JOB_POLL_FAILED"); })
      .finally(() => { if (mounted) setRecovering(false); });
    return () => { mounted = false; };
  }, [isNativeApp]);

  const hasSource = demo || sources.length > 0;
  const active = phase === "preparing" || phase === "training";
  const locked = active || picking || recovering;
  const prepared = phase === "ready" || phase === "training" || phase === "done";
  const errors = validate(prep, training);
  const nativeStage = nativeSnapshot?.stage;
  const prepStep = isNativeApp ? mobilePrepStageIndex(nativeStage) : Math.floor(progress * copy.stages.length / 100);
  const shownStage = phase === "preparing" ? prepStep : stage;
  const trainStep = progress < 12 ? 0 : progress < 90 ? 1 : 2;

  function invalidate() {
    setPhase("idle");
    setDatasetId(null);
    setPrepError(null);
    setTrainingError(null);
    setStopped(null);
    setStage(0);
    setNotice(null);
  }

  function updateTraining(changes: Partial<TrainingOptions>) {
    setTraining({ ...training, ...changes });
    setTrainingError(null);
    if (phase === "done") setPhase("ready");
    setStopped(null);
  }

  function addSources(incoming: Source[]) {
    if (job.current || incoming.length === 0) return;
    const ids = new Set(sources.map(({ id }) => id));
    const fresh = incoming.filter(({ id, name, size }) => {
      const format = name.slice(name.lastIndexOf(".") + 1).toLowerCase();
      if (!name.includes(".") || !audioFormats.includes(format) || size === 0 || ids.has(id)) return false;
      ids.add(id);
      return true;
    });
    if (fresh.length) {
      invalidate();
      setDemo(false);
      setSources([...sources, ...fresh]);
    }
    setNotice(fresh.length === incoming.length ? null : "skipped");
  }

  async function choose() {
    if (document.documentElement.dataset.preview || !("__TAURI_INTERNALS__" in window)) {
      fileInput.current?.click();
      return;
    }
    setPicking(true);
    try {
      const uris = await openSources({ preserveUri: true, filters: [{ name: copy.dataset, extensions: audioFormats }] });
      if (uris) addSources(uris.map((uri) => ({ id: uri, name: destFileName(uri) })));
    } catch (e) {
      setNotice(String(e).includes("PICK_DUPLICATE_NAME") ? "duplicateName" : "pickerError");
    } finally {
      setPicking(false);
    }
  }

  function start(kind: LabRequest["kind"]) {
    if (locked || job.current) return;
    if (kind === "preparing" && (!hasSource || errors.slice || (isNativeApp && !mobileAssetsReady))) return;
    if (kind === "training" && (!prepared || errors.name || errors.epochs || errors.learningRate
      || (isNativeApp && (!datasetId || !mobileCapabilities?.canTrain)))) return;
    setPhase(kind);
    setProgress(0);
    setPrepError(null);
    setTrainingError(null);
    setJobError(null);
    setPaused(false);
    setStopped(null);
    const request: LabRequest = {
      kind, sources, demo,
      datasetId: kind === "training" ? datasetId ?? undefined : undefined,
      prep: { sampleRateHz: prep.rate * 1000, sliceSec: Number(prep.slice), overlapSec: 0.3 },
      training: kind === "training" ? {
        name: training.name.trim(), epochs: Number(training.epochs), batchSize: training.batch,
        learningRate: Number(training.learningRate),
      } : undefined,
    };
    if (isNativeApp) {
      setNativeSnapshot(null);
      setNativeState("starting");
      void startMobileJob(request).then((snapshot) => {
        if (viewMounted.current) followMobileJob(snapshot);
      }).catch((error: unknown) => {
        if (!viewMounted.current) return;
        const code = (error instanceof Error ? error.message : String(error)).split(":", 1)[0]
          || (kind === "training" ? "RVC_MOBILE_TRAINING_FAILED" : "RVC_MOBILE_PREPROCESS_FAILED");
        if (kind === "training") setTrainingError(code);
        else setPrepError(code);
        setPhase(kind === "training" ? "ready" : "idle");
      });
      return;
    }
    job.current = previewAdapter.start(request, setProgress, (result) => {
      job.current = null;
      if (result?.errorCode) {
        setPrepError(result.errorCode);
        setStopped(kind);
        setPhase(kind === "preparing" ? "idle" : "ready");
        return;
      }
      setStage(copy.stages.length - 1);
      if (kind === "preparing") setDatasetId(result?.datasetId ?? `preview-${Date.now()}`);
      setPhase(kind === "preparing" ? "ready" : "done");
    });
  }

  function stop() {
    if (!active) return;
    job.current?.stop();
    if (isNativeApp) return;
    job.current = null;
    setStopped(phase);
    setPaused(false);
    setPhase(phase === "training" ? "ready" : "idle");
  }

  const pendingControl = isNativeApp && ["starting", "pausing", "cancelling", "finishing"].includes(nativeState ?? "");
  const trainStageKey = mobileTrainStageKey(nativeStage);
  const runningStageLabel = isNativeApp
    ? phase === "preparing"
      ? nativeSnapshot ? copy.stages[prepStep] : copy.mobileStartingPrep
      : trainStageKey
        ? copy.mobileTrainingStages[trainStageKey]
        : copy.mobileStartingTrain
    : phase === "preparing" ? copy.stages[prepStep] : copy.trainStages[trainStep];
  const isPrepProgress = isNativeApp && phase === "preparing";
  const progressValue = isPrepProgress ? nativeSnapshot && nativeSnapshot.total > 0 ? nativeSnapshot.completed : undefined
    : isNativeApp && (!nativeSnapshot || nativeStage === "loading-graphs" || nativeStage === "exporting-model") ? undefined : progress;
  const progressMax = isPrepProgress ? Math.max(1, nativeSnapshot?.total ?? 0) : 100;
  const visibleProgress = progressValue === undefined ? null : Math.floor(100 * progressValue / progressMax);
  const progressCount = isNativeApp && nativeSnapshot
    ? (phase === "training" ? copy.mobileSteps : prepStep === 1 || prepStep === 2 || prepStep === 3 ? copy.mobileSlices : copy.mobileFiles)(nativeSnapshot.completed, nativeSnapshot.total)
    : null;
  const controls = active && <div className="vl-controls">
    <div className="vl-status">
      <span role="status">{paused ? copy.paused : isNativeApp ? copy.mobileProgress : copy.simulation} · {runningStageLabel}</span>
      {visibleProgress !== null && <strong className="mono">{visibleProgress}%</strong>}
    </div>
    <progress value={progressValue} max={progressMax} aria-label={runningStageLabel} />
    {progressCount && <p>{progressCount}</p>}
    <div className="vl-actions">
      <button className="vl-primary" disabled={pendingControl} data-testid={paused ? "lab-resume" : "lab-pause"} onClick={() => {
        if (paused) job.current?.resume(); else job.current?.pause();
        if (!isNativeApp) setPaused(!paused);
      }}>
        <svg aria-hidden="true" viewBox="0 0 16 16" width="16" height="16" fill="currentColor">
          <path d={paused ? "M4 1l10 7-10 7z" : "M3 2h3v12H3zM10 2h3v12h-3z"} />
        </svg>{paused ? copy.resume : copy.pause}
      </button>
      <button data-testid="lab-stop" disabled={pendingControl && nativeState !== "pausing"} onClick={stop}>{copy.stop}</button>
    </div>
  </div>;

  return <section className="voice-lab" data-testid="voice-lab" data-state={phase} data-paused={paused} aria-label={copy.title}>
    {detailJob && <MobileTrainingDetails key={detailJob.jobId} initial={detailJob} copy={copy} onClose={() => setDetailJob(null)} />}
    <div className="vl-body">
      <header className="vl-heading">
        <div><h1>{copy.title}</h1><span className="vl-badge">RVC v2</span></div>
        <p><strong>{isNativeApp ? copy.training : copy.preview}</strong>{isNativeApp ? copy.mobileDisclaimer : copy.disclaimer}</p>
        {isNativeApp && <p className="vl-stage-detail" role="status" data-testid="lab-mobile-capability">
          {mobileProbeFailed
            ? copy.mobileProbeFailed
            : !mobileCapabilities
              ? copy.mobileProbePending
                  : <>{mobileCapabilities.runtimeTrainingEnabled
                    ? copy.mobileRuntimeReady(mobileCapabilities.ortVersion || "unknown")
                    : copy.mobileProbeFailed} {mobileCapabilities.preprocessingAvailable ? copy.mobilePreprocessingReady : copy.mobilePreprocessingMissing} {mobileCapabilities.canTrain ? copy.mobileTrainReady : trainingAssetsLoading ? copy.mobileTrainingAssetsLoading : trainingAssetsFailed ? copy.mobileTrainingAssetsFailed : copy.mobilePipelineUnavailable}</>}
        </p>}
        {jobError && <p className="vl-error" role="alert">{backendErrorMessage(jobError) ?? copy.mobileJobError}</p>}
      </header>

      <div className="vl-layout">
        <div className="vl-card vl-sources">
          <h2><span>01</span>{copy.dataset}</h2>
          <p>{copy.guidance}</p>
          <input hidden data-testid="lab-files" ref={fileInput} type="file" multiple disabled={locked}
            accept={audioFormats.map((format) => `.${format}`).join(",")} onChange={(e) => {
              addSources(Array.from(e.target.files ?? [], (file) => ({
                id: `${file.name}/${file.lastModified}/${file.size}`, name: file.name, size: file.size, file,
              })));
              e.target.value = "";
            }} />
          {hasSource && <div className="vl-selection">
            <div className="vl-status">
              <strong>{demo ? copy.sample : copy.count(sources.length)}</strong>
              <button className="vl-link" disabled={locked} data-testid="lab-clear" onClick={() => {
                setSources([]); setDemo(false); invalidate();
              }}>{copy.clear}</button>
            </div>
            {!demo && <ul>{sources.map((source) => <li key={source.id}>
              <Icon name="audio" size={17} />
              <span title={source.name} className="selectable">{source.name}</span>
              <button className="vl-link" disabled={locked} data-testid="lab-remove" aria-label={`${copy.remove} ${source.name}`} onClick={() => {
                setSources(sources.filter(({ id }) => id !== source.id)); invalidate();
              }}><Icon name="close" size={17} /></button>
            </li>)}</ul>}
          </div>}
          <button className={hasSource ? "vl-add" : "vl-pick"} disabled={locked} data-testid="lab-pick" onClick={choose}>
            {!hasSource && <WaveMark />}
            <span><Icon name={hasSource ? "plus" : "folder"} size={18} />{sources.length ? copy.add : copy.pick}</span>
            {!hasSource && <small>WAV · FLAC · MP3 · M4A · OGG · AAC · OPUS</small>}
          </button>
          {!isNativeApp && !hasSource && <button className="vl-link vl-demo" data-testid="lab-demo" disabled={locked} onClick={() => {
            invalidate(); setDemo(true);
          }}>{copy.demo}<Icon name="chevron" size={14} /></button>}
          {notice && <p className="vl-error" role="alert">{copy[notice]}</p>}
        </div>

        <div className="vl-card vl-prep">
          <h2><span>02</span>{copy.prep}</h2>
          {isNativeApp ? <p>{copy.mobileProfile}</p> : <div className="vl-pair">
            <label>{copy.rate}
              <select value={prep.rate} disabled={locked} data-testid="lab-rate" onChange={(e) => {
                setPrep({ ...prep, rate: Number(e.target.value) as PrepOptions["rate"] }); invalidate();
              }}>{sampleRates.map((rate) => <option key={rate} value={rate}>{rate} kHz</option>)}</select>
            </label>
            <label>{copy.slice}
              <input type="number" inputMode="decimal" min="1.5" max="8" step="any" disabled={locked} value={prep.slice}
                data-testid="lab-slice" aria-invalid={errors.slice} onChange={(e) => {
                  setPrep({ ...prep, slice: e.target.value }); invalidate();
                }} />
            </label>
          </div>}
          {errors.slice && <p className="vl-error" role="alert">{copy.sliceError}</p>}
          <div className="vl-stages" role="group" aria-label={copy.prep}>
            {copy.stages.map((text, i) => <button key={i} data-testid={`lab-stage-${i}`} aria-pressed={shownStage === i}
              className={prepared || (phase === "preparing" && i < prepStep) ? "vl-past" : ""}
              disabled={phase === "preparing"} onClick={() => setStage(i)}>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true"><path d={stageIcons[i]} /></svg>
              <span>{text}</span>
            </button>)}
          </div>
          <p className="vl-stage-detail">{isNativeApp && shownStage === 3 ? copy.mobileIndexDetail : copy.details[shownStage]}</p>
          {phase === "preparing" ? controls : <>
            <p className={prepError || mobileAssetsFailed ? "vl-error" : prepared ? "vl-success" : ""} role={prepError || mobileAssetsFailed ? "alert" : "status"}>{prepError ? backendErrorMessage(prepError) ?? `${copy.prepFailed} (${prepError})` : mobileAssetsFailed ? copy.mobileAssetsFailed : isNativeApp && !mobileAssetsReady ? copy.mobileAssetsLoading : stopped === "preparing" ? (isNativeApp ? copy.mobileStopped : copy.stopped) : prepared ? (isNativeApp ? copy.mobilePrepDone : copy.prepDone) : !hasSource ? (isNativeApp ? copy.mobileNeedSource : copy.needSource) : null}</p>
            <button className={prepared ? "vl-add" : "vl-primary"} data-testid="lab-prep" disabled={locked || errors.slice || !hasSource || (isNativeApp && !mobileAssetsReady)}
              onClick={() => start("preparing")}>{isNativeApp ? copy.mobilePrepare : prepared ? copy.repeatPrep : copy.prepare}<Icon name="chevron" size={17} /></button>
          </>}
          {isNativeApp && prepared && datasetId && <DatasetOutput key={datasetId} datasetId={datasetId} copy={copy} />}
        </div>

        <div className="vl-card vl-training">
          <h2><span>03</span>{copy.training}</h2>
          <div className="vl-pair">
            <label>{copy.name}
              <input disabled={locked} data-testid="lab-name" type="text" value={training.name} maxLength={64} aria-invalid={errors.name}
                onChange={(e) => updateTraining({ name: e.target.value })} />
            </label>
            <label>{copy.epochs}
              <input disabled={locked} data-testid="lab-epochs" type="number" inputMode="numeric" min="1" max="20000" value={training.epochs}
                aria-invalid={errors.epochs} onChange={(e) => updateTraining({ epochs: e.target.value })} />
            </label>
          </div>
          {errors.name && <p className="vl-error" role="alert">{copy.nameError}</p>}
          {errors.epochs && <p className="vl-error" role="alert">{copy.epochError}</p>}
          <details>
            <summary data-testid="lab-advanced"><Icon name="settings" size={17} />{copy.advanced}<Icon name="chevron" size={16} /></summary>
            <div className="vl-pair">
              <label>{copy.batch}
                <select disabled={locked || isNativeApp} data-testid="lab-batch" value={training.batch} onChange={(e) => updateTraining({ batch: Number(e.target.value) })}>
                  {(isNativeApp ? [1] : [1, 2, 4, 8]).map((n) => <option value={n} key={n}>{n}</option>)}
                </select>
              </label>
              <label>{copy.lr}
                <input disabled={locked} type="number" inputMode="decimal" step="any" min={0} max={0.01} data-testid="lab-lr" aria-invalid={errors.learningRate}
                  value={training.learningRate} onChange={(e) => updateTraining({ learningRate: e.target.value })} />
              </label>
            </div>
          </details>
          {errors.learningRate && <p className="vl-error" role="alert">{copy.lrError}</p>}
          {phase === "training" ? controls : <>
          {trainingError && <p className="vl-error" role="alert">{backendErrorMessage(trainingError) ?? `${copy.mobileTrainingError} (${trainingError})`}</p>}
          <p className={phase === "done" ? "vl-success" : ""} role="status">{stopped === "training" ? (isNativeApp ? copy.mobileStopped : copy.stopped) : phase === "done" ? (isNativeApp ? copy.mobileDone : copy.done) : !prepared ? (isNativeApp ? copy.mobileTrainingHint : copy.trainingHint) : isNativeApp && !mobileCapabilities?.canTrain ? copy.mobileTrainNotReady : null}</p>
            <button className="vl-primary" data-testid="lab-train" disabled={locked || !prepared || (isNativeApp && (!datasetId || !mobileCapabilities?.canTrain)) || errors.name || errors.epochs || errors.learningRate}
              onClick={() => start("training")}>{isNativeApp ? copy.mobileStart : phase === "done" ? copy.again : copy.start}<Icon name="chevron" size={17} /></button>
          </>}
          {isNativeApp && nativeSnapshot?.kind === "training" && <button className="vl-add" data-testid="lab-training-details" onClick={() => setDetailJob(nativeSnapshot)}>{copy.detailTitle}<Icon name="chevron" size={17} /></button>}
        </div>
      </div>
    </div>
  </section>;
}
