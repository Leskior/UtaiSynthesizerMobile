export const audioFormats = ["wav", "flac", "mp3", "m4a", "ogg", "aac", "opus"];
export const sampleRates = [32, 40, 48] as const;
export type Source = { id: string; name: string; size?: number; file?: File };
export type PrepOptions = { rate: (typeof sampleRates)[number]; slice: string };
export type TrainingOptions = { name: string; epochs: string; batch: number; learningRate: string };

export function validate(prep: PrepOptions, training: TrainingOptions) {
  const epochs = Number(training.epochs);
  const rate = Number(training.learningRate);
  const slice = Number(prep.slice);
  return {
    slice: !Number.isFinite(slice) || slice < 1.5 || slice > 8,
    name: !training.name.trim() || /[\\/:*?"<>|]/.test(training.name) || /^\.+$/.test(training.name.trim()),
    epochs: !Number.isInteger(epochs) || epochs < 1 || epochs > 20000,
    learningRate: !Number.isFinite(rate) || rate <= 0 || rate > 0.01,
  };
}

export type LabRequest = {
  kind: "preparing" | "training";
  datasetId?: string;
  sources: readonly Source[];
  demo: boolean;
  prep: { sampleRateHz: number; sliceSec: number; overlapSec: number };
  training?: { name: string; epochs: number; batchSize: number; learningRate: number };
};

export interface LabJob {
  pause(): void;
  resume(): void;
  stop(): void;
  /** Release this view's polling/UI subscription without cancelling the app-owned job. */
  detach?(): void;
}

// Replace this adapter at the integration boundary, together with the preview-only copy.
// The preview deliberately never opens a source, writes a file or fabricates model metrics.
export interface LabAdapter {
  start(request: LabRequest, onProgress: (percent: number) => void, onComplete: (result?: { datasetId?: string; errorCode?: string }) => void): LabJob;
}

export const previewAdapter: LabAdapter = {
  start(request, onProgress, onComplete) {
    const intervalMs = request.kind === "preparing" ? 90 : 120;
    let progress = 0;
    let timer: number | undefined;
    function pause() {
      window.clearInterval(timer);
      timer = undefined;
    }
    function resume() {
      if (timer !== undefined) return;
      timer = window.setInterval(() => {
        progress += 2;
        if (progress < 100) onProgress(progress);
        else {
          pause();
          onComplete();
        }
      }, intervalMs);
    }
    resume();
    return { pause, resume, stop: pause };
  },
};
