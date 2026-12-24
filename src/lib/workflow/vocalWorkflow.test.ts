import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ProcessedOutput, Segment, Track, Workflow } from "../../types/project";

const { native, bake, render, preflight } = vi.hoisted(() => ({
  native: vi.fn(), bake: vi.fn(), render: vi.fn(), preflight: vi.fn(),
}));
vi.mock("../invoke", () => ({ invoke: native }));
vi.mock("../log", () => ({ activityLogsEnabled: () => false, logToBackend: vi.fn() }));
vi.mock("../../i18n", () => ({ default: { t: (key: string) => key } }));
vi.mock("../vocal/vocalRender", () => ({
  currentVocalBake: bake, ensureDictionarySig: vi.fn(async () => "dict"), preflightVocalModels: preflight,
  renderVocalPart: render, vocalRenderErrorMessage: (e: Error) => e.message, isVocalCancelError: () => false,
}));
import { executeWorkflow, executeSingleNode, collectCachedPaths, depositFromCache, rehydrateRenderState } from "./engine";
import { useProjectStore } from "../../store/project";
import { useWorkflowStore } from "../../store/workflow";
import { useMsstModelStore } from "../../store/msst-models";
import { audibleSegmentLanes, vocalWorkflowKey } from "../vocal/workflowLanes";

const io = (id: string, nodeType: "input" | "output") => ({ id, nodeType, position: { x: 0, y: 0 }, params: {} });
const edge = (fromNode: string, toNode: string) => ({ fromNode, toNode, fromPort: 0, toPort: 0 });
const graph: Workflow = { nodes: [io("i", "input"), io("o", "output")], connections: [edge("i", "o")] };
const transpose: Workflow = {
  nodes: [...graph.nodes, { id: "p", nodeType: "transpose", position: { x: 0, y: 0 }, params: { semitones: 2 } }],
  connections: [edge("i", "p"), edge("p", "o")],
};
const dry: ProcessedOutput = { laneId: "vocal", laneLabel: "Vocal", outputNodeId: "vocal", audioPath: "/dry.wav", totalDurationMs: 8000, offsetMs: 500, renderedSig: "score" };
const clip = (workflow = graph): Segment => ({
  id: "s", startTick: 960, durationTicks: 960, workflow,
  content: { type: "notes", notes: [{ id: "n", tick: 0, duration: 480, lyric: "a", pitch: 60, velocity: 100 }] },
  processedOutputs: [dry],
});
const track = (seg: Segment): Track => ({
  id: "t", name: "Vocal", trackType: "vocal", segments: [seg], volumeDb: 0, pan: 0,
  muted: false, solo: false, expanded: true, laneControls: {}, voiceModel: "Test",
});
const setClip = (seg: Segment) => useProjectStore.setState({ tracks: [track(seg)], tempo: 120 });
const liveClip = () => useProjectStore.getState().tracks[0]!.segments[0]!;

beforeEach(() => {
  native.mockReset().mockImplementation(async (cmd: string, args: { outputPath?: string }) => {
    if (cmd === "ensure_cache_dir") return "/run";
    if (cmd === "load_audio_file") return { duration_ms: 1000, peaks: [0.5] };
    if (cmd === "transpose_audio") return { output_path: args.outputPath };
  });
  bake.mockReset().mockImplementation((_track: Track, seg: Segment) => seg.processedOutputs?.find(o => o.laneId === "vocal"));
  render.mockReset();
  preflight.mockReset().mockResolvedValue(true);
  useMsstModelStore.setState({ fetchInstalled: async () => {} });
  useWorkflowStore.setState({ executions: {}, nodeStatuses: {}, nodeOutputs: {}, nodeErrors: {} });
  setClip(clip());
});

describe("a notes clip's audio workflow", () => {
  it("publishes the correctly windowed vocal on a direct connection and never removes the dry bake", async () => {
    await expect(executeWorkflow("s", liveClip(), graph)).resolves.toBe(1);
    expect(native).toHaveBeenCalledWith("window_vocal_workflow_audio", { path: "/dry.wav", startMs: 500, durationMs: 1000, outputPath: "/run/vocal-input.wav" });
    expect(render).not.toHaveBeenCalled();
    expect(await depositFromCache("t", "s", graph)).toBe(true);
    const seg = liveClip();
    expect(seg.processedOutputs?.map(o => o.laneId)).toEqual(["o::i:0", "vocal"]);
    expect(audibleSegmentLanes(track(seg), seg).map(o => o.audioPath)).toEqual(["/run/vocal-input.wav"]);
    expect(audibleSegmentLanes({ ...track(seg), playOriginal: true }, seg)).toEqual([dry]);
    expect(audibleSegmentLanes(track(seg), seg, false)).toEqual([dry]);

    useWorkflowStore.setState({ nodeOutputs: {}, executions: {} });
    rehydrateRenderState("s", seg);
    expect(collectCachedPaths("s", "o", graph).paths[0]?.audioPath).toBe("/run/vocal-input.wav");
    const resized = { ...seg, durationTicks: 480 };
    setClip(resized);
    expect(collectCachedPaths("s", "o", graph).paths).toEqual([]);
    expect(audibleSegmentLanes(track(resized), resized)).toEqual([dry]);
  });

  it("renders the voice if needed and sends the cropped result into a single effect node", async () => {
    setClip({ ...clip(transpose), processedOutputs: [] });
    render.mockImplementation(async () => setClip(clip(transpose)));
    await executeSingleNode("s", liveClip(), transpose, "p");
    expect(render).toHaveBeenCalledOnce();
    expect(native).toHaveBeenCalledWith("transpose_audio", expect.objectContaining({ path: "/run/vocal-input.wav", semitones: 2 }));
    await depositFromCache("t", "s", transpose);
    const seg = liveClip();
    expect(audibleSegmentLanes(track(seg), seg)[0]?.laneId).toBe("o::p:0");
    const edited = { ...seg, workflow: { ...transpose, nodes: transpose.nodes.map(n => n.id === "p" ? { ...n, params: { semitones: 5 } } : n) } };
    expect(vocalWorkflowKey(edited)).not.toBe(vocalWorkflowKey(seg));
    expect(audibleSegmentLanes(track(edited), edited)).toEqual([dry]);
  });
});
