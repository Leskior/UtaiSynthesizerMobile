import { expect, it } from "vitest";
import { buildVoiceOptions, RVC_DEFAULTS, SOVITS_DEFAULTS } from "./voiceDefaults";

for (const [backend, defaults] of [["RVC", RVC_DEFAULTS], ["SoVITS", SOVITS_DEFAULTS]] as const) {
  it(`${backend} ignores legacy GPU extraction in workflow IPC without mutating the node`, () => {
    const params = { voiceName: "Test", gpu_extract: true, f0_shift: 3 };
    expect(buildVoiceOptions(defaults, params)).toEqual({ ...defaults, f0_shift: 3 });
    expect(params.gpu_extract).toBe(true);
  });
}
