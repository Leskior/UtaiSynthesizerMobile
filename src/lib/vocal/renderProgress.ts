export type RenderStage = "preparing" | "loading" | "features" | "decode" | "postprocess" | "saving" | "waveform";

export interface RenderProgressEvent {
  request_id: string;
  node_id: string;
  stage: RenderStage;
  progress: number | null;
  pass: number;
  passes: number;
  chunk: number;
  chunks: number;
}

export interface VocalRenderProgress {
  requestId: string;
  segmentId: string;
  trackName: string;
  startedAt: number;
  stage: RenderStage;
  progress: number | null;
  pass: number;
  passes: number;
  chunk: number;
  chunks: number;
  cancelling: boolean;
}

const stages = new Set<RenderStage>(["preparing", "loading", "features", "decode", "postprocess", "saving", "waveform"]);

/** Scope events to one invocation. Progress is per pass: repairs can add passes dynamically. */
export function applyRenderProgress(current: VocalRenderProgress, event: RenderProgressEvent): VocalRenderProgress {
  if (event.request_id !== current.requestId || event.node_id !== current.segmentId || current.cancelling) return current;
  if (!stages.has(event.stage)) return current;
  if (event.pass > 0 && current.pass > event.pass) return current;
  const fraction = typeof event.progress === "number" && Number.isFinite(event.progress)
    ? Math.min(0.99, Math.max(0, event.progress)) : null;
  const previous = event.pass > current.pass ? null : current.progress;
  const progress = fraction === null ? previous : Math.max(previous ?? 0, fraction);
  const count = (value: number) => Number.isFinite(value) ? Math.max(0, Math.floor(value)) : 0;
  return { ...current, stage: event.stage, progress, pass: count(event.pass), passes: count(event.passes), chunk: count(event.chunk), chunks: count(event.chunks) };
}
