import { expect, it, vi } from "vitest";
import type { Segment, Track } from "../../types/project";

const native = vi.hoisted(() => ({
  calls: [] as Array<{ name: string; args: Record<string, unknown> }>,
  onNextRender: undefined as (() => void) | undefined,
}));
vi.mock("../invoke", () => ({
  invoke: async (name: string, args: Record<string, unknown>) => {
    native.calls.push({ name, args });
    if (name === "render_vocal_segment" && native.onNextRender) {
      const onRender = native.onNextRender;
      native.onNextRender = undefined;
      onRender();
    }
    if (name === "ensure_cache_dir") return `/test/${native.calls.length}`;
    if (name === "load_audio_file") return { duration_ms: 1900, peaks: [0.5, 0.7] };
    return undefined;
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("../../i18n", () => ({ default: { t: (key: string) => key } }));
vi.mock("../project/projectFile", () => ({ getLoadEpoch: () => 1 }));
vi.mock("../../store/voice-models", () => ({
  useVoiceModelStore: { getState: () => ({ models: { rvc: [{ name: "Teto", path: "teto.onnx" }] } }) },
}));

import { DEFAULT_VOCAL_PARAMS, useProjectStore } from "../../store/project";
import { renderVocalPart, setDictionarySig, vocalBlocksForPart, vocalReadyRegions } from "./vocalRender";

it("renders one of three blocks after a committed pitch edit and assembles the prior two", async () => {
  const segment: Segment = {
    id: "part", startTick: 0, durationTicks: 5760,
    content: {
      type: "notes", notes: [60, 62, 64, 67, 60, 64].map((pitch, index) => ({
        id: `${index}`, tick: (index + Math.floor(index / 2)) * 720, duration: 720,
        pitch, lyric: ["あ", "い", "う", "え", "お", "あ"][index]!, velocity: 100,
      })),
    },
  };
  const legacyOptions = { gpu_extract: true, f0_shift: 0 };
  const track: Track = {
    id: "track", name: "Teto", voiceModel: "Teto", trackType: "vocal", segments: [segment],
    vocalParams: {
      ...DEFAULT_VOCAL_PARAMS, backend: "rvc", rangeExtend: true,
      rvc: legacyOptions, sovits: legacyOptions,
    },
    volumeDb: 0, pan: 0, muted: false, solo: false, expanded: true, laneControls: {},
  };
  const live = () => useProjectStore.getState().tracks[0]!;
  const renderCalls = () => native.calls.filter(({ name }) => name === "render_vocal_segment");
  setDictionarySig("dict");
  useProjectStore.setState({ tracks: [track], tempo: 120 });
  await renderVocalPart(live(), live().segments[0]!, 120, "voice");
  const initial = renderCalls();
  expect(initial).toHaveLength(3);
  for (const { args } of initial) {
    expect(args.options).not.toHaveProperty("rvc.gpu_extract");
    expect(args.options).not.toHaveProperty("sovits.gpu_extract");
  }
  expect(live().vocalParams).toMatchObject({ rvc: { gpu_extract: true }, sovits: { gpu_extract: true } });

  useProjectStore.getState().applyNoteEdits("track", "part", { update: { "0": { pitch: 61 } } });
  const edited = live().segments[0]!;
  const plan = vocalBlocksForPart(live(), edited, 120);
  expect(vocalReadyRegions(live(), edited, 120, plan).map((region) => !!region.audio)).toEqual([false, true, true]);
  await renderVocalPart(live(), edited, 120, "voice");
  expect(renderCalls()).toHaveLength(4);
  const assemblies = native.calls.filter(({ name }) => name === "assemble_vocal_blocks");
  const assembly = assemblies[assemblies.length - 1]!.args;
  expect(assembly.blocks).toEqual([
    expect.objectContaining({ path: renderCalls()[3]!.args.outputPath }),
    expect.objectContaining({ path: initial[1]!.args.outputPath }),
    expect.objectContaining({ path: initial[2]!.args.outputPath }),
  ]);
  expect(assembly.totalFrames).toBe(300);
  expect(vocalReadyRegions(live(), live().segments[0]!, 120, plan)).toHaveLength(1);
  expect(vocalReadyRegions(live(), live().segments[0]!, 120, plan, true).map((region) => region.audio?.path)).toEqual([
    renderCalls()[3]!.args.outputPath, initial[1]!.args.outputPath, initial[2]!.args.outputPath,
  ]);

  const baked = live().segments[0]!.processedOutputs;
  useProjectStore.getState().applyNoteEdits("track", "part", { update: { "0": { pitch: 65 } } });
  native.onNextRender = () => {
    useProjectStore.getState().applyNoteEdits("track", "part", { update: { "2": { pitch: 65 } } });
  };
  await expect(renderVocalPart(live(), live().segments[0]!, 120, "voice")).rejects.toThrow("CANCELLED");
  expect(renderCalls()).toHaveLength(5);
  expect(live().segments[0]!.processedOutputs).toBe(baked);
  const successor = live().segments[0]!;
  const successorPlan = vocalBlocksForPart(live(), successor, 120);
  expect(vocalReadyRegions(live(), successor, 120, successorPlan).map((region) => !!region.audio)).toEqual([true, false, true]);
  await renderVocalPart(live(), successor, 120, "voice");
  expect(renderCalls()).toHaveLength(6);
});
