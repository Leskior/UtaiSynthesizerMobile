import { describe, expect, it, vi } from "vitest";
import { applyRenderProgress, type RenderProgressEvent, type VocalRenderProgress } from "./renderProgress";
import { useVocalRenderStore } from "../../store/vocal-render";

const initial: VocalRenderProgress = { requestId: "new", segmentId: "s", trackName: "Voice", startedAt: 0, stage: "loading", progress: null, pass: 0, passes: 0, chunk: 0, chunks: 0, cancelling: false };
const event = (overrides: Partial<RenderProgressEvent> = {}): RenderProgressEvent => ({ request_id: "new", node_id: "s", stage: "decode", progress: .2, pass: 1, passes: 3, chunk: 1, chunks: 4, ...overrides });

describe("vocal progress event routing", () => {
  it("ignores late events from a prior render of the same segment and other nodes", () => {
    expect(applyRenderProgress(initial, event({ request_id: "old" }))).toBe(initial);
    expect(applyRenderProgress(initial, event({ node_id: "other" }))).toBe(initial);
  });
  it("keeps progress monotonic within a pass and starts a new bar for each repair", () => {
    const state = applyRenderProgress(initial, event({ progress: .6 }));
    expect(applyRenderProgress(state, event({ progress: .4 })).progress).toBe(.6);
    const next = applyRenderProgress(state, event({ stage: "features", pass: 2, progress: .02 }));
    expect(next.progress).toBe(.02);
    expect(next.pass).toBe(2);
    expect(applyRenderProgress(next, event({ pass: 2, progress: 1 })).progress).toBe(.99);
    expect(applyRenderProgress(next, event({ pass: 1 }))).toBe(next);
  });
  it("handles unknown totals and invalid values without NaN or fabricated progress", () => {
    expect(applyRenderProgress(initial, event({ progress: null })).progress).toBeNull();
    const next = applyRenderProgress(initial, event({ progress: NaN, chunks: Infinity, chunk: -4 }));
    expect(next.progress).toBeNull();
    expect(next.chunks).toBe(0);
    expect(next.chunk).toBe(0);
  });
  it("freezes on cancellation and does not let old completion clear a new render", () => {
    const store = useVocalRenderStore.getState;
    store().start("old", "s", "Voice");
    store().cancel("old");
    const cancelled = store().current;
    store().update(event({ request_id: "old" }));
    expect(store().current).toBe(cancelled);
    store().start("new", "s", "Voice");
    store().finish("old");
    expect(store().current?.requestId).toBe("new");
    store().finish("new");
    expect(store().current).toBeNull();
  });
});

describe("render progress listener lifecycle", () => {
  it("listens before invoking, scopes events, and cleans up on backend failure while retaining old audio", async () => {
    vi.resetModules();
    const unlisten = vi.fn();
    const calls: string[] = [];
    let receive: (event: { payload: RenderProgressEvent }) => void = () => {};
    vi.doMock("@tauri-apps/api/event", () => ({ listen: vi.fn(async (_name, callback) => { calls.push("listen"); receive = callback; return unlisten; }) }));
    vi.doMock("../invoke", () => ({ invoke: vi.fn(async (command: string, args: Record<string, unknown>) => {
      calls.push(command);
      if (command === "ensure_cache_dir") return "/cache";
      if (command === "render_vocal_segment") {
        receive({ payload: event({ request_id: args.requestId as string, node_id: args.nodeId as string }) });
        throw new Error("controlled render failure");
      }
    }) }));
    vi.doMock("../../i18n", () => ({ default: { t: (key: string) => key } }));
    const { renderVocalSegment } = await import("./vocalRender");
    const { useProjectStore } = await import("../../store/project");
    const { useAppStore } = await import("../../store/app");
    const old = [{ laneId: "old", audioPath: "/previous.wav" }];
    useProjectStore.setState({ tracks: [{ id: "t", name: "Track", segments: [{ id: "s", processedOutputs: old }] }] as never });
    await expect(renderVocalSegment({ trackId: "t", segmentId: "s", laneLabel: "Voice", voiceName: "V", modelPath: "/m.onnx", triples: [], f0Cents: [], f0Voiced: [], loudnessEnv: [], formantEnv: [], options: {} as never })).rejects.toThrow("controlled render failure");
    expect(calls.slice(0, 3)).toEqual(["listen", "ensure_cache_dir", "render_vocal_segment"]);
    expect(unlisten).toHaveBeenCalledOnce();
    expect(useAppStore.getState().vocalRenderActive).toBe(false);
    expect(useProjectStore.getState().tracks[0]?.segments[0]?.processedOutputs?.[0]?.audioPath).toBe("/previous.wav");
    const progress = await import("../../store/vocal-render");
    expect(progress.useVocalRenderStore.getState().current).toBeNull();
  });
});
