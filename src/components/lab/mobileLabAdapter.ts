import { invoke } from "../../lib/invoke";
import type { LabJob, LabRequest } from "./labPreview";

export type JobSnapshot = {
  jobId: string;
  seq: number;
  kind: string;
  state: string;
  stage: string;
  completed: number;
  total: number;
  datasetId?: string | null;
  runId?: string | null;
  errorCode?: string | null;
  trainingOptions?: { name: string; epochs: number; batch: number; learningRate: number };
};

const terminal = (snapshot: JobSnapshot) => ["ready", "failed", "cancelled"].includes(snapshot.state);

export function mobilePrepStageIndex(stage?: string) {
  switch (stage) {
    case "extracting-pitch": return 1;
    case "extracting-features":
    case "f0-contentvec": return 2;
    case "indexing-dataset": return 3;
    case "validating-dataset": return 4;
    default: return 0;
  }
}

export function mobileTrainStageKey(stage?: string) {
  switch (stage) {
    case "loading-graphs":
    case "building-batch":
    case "training-step":
    case "exporting-model": return stage;
    default: return undefined;
  }
}

export function watchMobileJob(
  initial: JobSnapshot,
  onSnapshot: (snapshot: JobSnapshot) => void,
  onError: (code: string) => void,
): LabJob {
  let live = true;
  let polling = false;
  let lastSeq = -1;

  const detach = () => { live = false; window.clearInterval(timer); };
  const publish = (snapshot: JobSnapshot) => {
    if (!live || snapshot.seq <= lastSeq) return;
    lastSeq = snapshot.seq;
    if (terminal(snapshot)) detach();
    onSnapshot(snapshot);
  };
  const poll = async () => {
    if (!live || polling) return;
    polling = true;
    try {
      const current = await invoke<JobSnapshot | null>("get_rvc_mobile_job", { jobId: initial.jobId });
      if (!current && live) {
        detach();
        onError("RVC_MOBILE_JOB_NOT_FOUND");
      }
      if (current) publish(current);
    } catch {
      if (live) onError("RVC_MOBILE_JOB_POLL_FAILED");
    } finally {
      polling = false;
    }
  };
  const control = (action: string) => {
    if (!live) return;
    void invoke<JobSnapshot>("control_rvc_mobile_job", { jobId: initial.jobId, action })
      .then(publish)
      .catch(() => { if (live) onError("RVC_MOBILE_JOB_CONTROL_FAILED"); });
  };
  const timer = window.setInterval(() => { void poll(); }, 700);
  queueMicrotask(() => publish(initial));
  return {
    pause: () => control("pause"),
    resume: () => control("resume"),
    stop: () => control("cancel"),
    detach,
  };
}

export async function getMobileJob(): Promise<JobSnapshot | null> {
  return invoke<JobSnapshot | null>("get_rvc_mobile_job");
}

export async function startMobileJob(request: LabRequest): Promise<JobSnapshot> {
  const profileId = "rvc-v2-40k-768";
  if (request.kind === "training") {
    const { datasetId, training } = request;
    if (!datasetId || !training) throw new Error("RVC_MOBILE_DATASET_NOT_READY");
    return invoke<JobSnapshot>("start_rvc_mobile_training", {
      datasetId, profileId, modelName: training.name, epochs: training.epochs,
      batchSize: training.batchSize, learningRate: training.learningRate,
    });
  }
  if (request.prep.sampleRateHz !== 40000) throw new Error("RVC_MOBILE_PROFILE_UNSUPPORTED");
  const sources = [];
  for (const source of request.sources) {
    const path = await invoke<string>("materialize_uri", {
      uri: source.id,
      suggestedName: source.name,
      group: `rvc-${crypto.randomUUID()}`,
    });
    sources.push({ path, name: source.name });
  }
  return invoke<JobSnapshot>("start_rvc_mobile_preprocessing", { sources, profileId });
}
