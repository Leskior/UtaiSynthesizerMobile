import { create } from "zustand";
import { applyRenderProgress, type RenderProgressEvent, type VocalRenderProgress } from "../lib/vocal/renderProgress";

interface VocalRenderState {
  current: VocalRenderProgress | null;
  start: (requestId: string, segmentId: string, trackName: string) => void;
  update: (event: RenderProgressEvent) => void;
  cancel: (requestId: string) => void;
  finish: (requestId: string) => void;
}

export const useVocalRenderStore = create<VocalRenderState>((set) => ({
  current: null,
  start: (requestId, segmentId, trackName) => set({ current: {
    requestId, segmentId, trackName, startedAt: Date.now(), stage: "preparing", progress: null,
    pass: 0, passes: 0, chunk: 0, chunks: 0, cancelling: false,
  } }),
  update: (event) => set((s) => {
    if (!s.current) return s;
    const next = applyRenderProgress(s.current, event);
    return next === s.current ? s : { current: next };
  }),
  cancel: (requestId) => set((s) => s.current?.requestId === requestId ? { current: { ...s.current, cancelling: true } } : s),
  finish: (requestId) => set((s) => s.current?.requestId === requestId ? { current: null } : s),
}));
