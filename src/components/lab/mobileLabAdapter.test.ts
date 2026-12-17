import { expect, it } from "vitest";
import { labCopy } from "./labCopy";
import { mobilePrepStageIndex, mobileTrainStageKey } from "./mobileLabAdapter";

it("shows the native phase even before the first source file has completed", () => {
  expect(mobilePrepStageIndex("decode-slice")).toBe(0);
  expect(mobilePrepStageIndex("extracting-pitch")).toBe(1);
  expect(mobilePrepStageIndex("extracting-features")).toBe(2);
  expect(mobilePrepStageIndex("f0-contentvec")).toBe(2);
  expect(mobilePrepStageIndex("indexing-dataset")).toBe(3);
  expect(mobilePrepStageIndex("validating-dataset")).toBe(4);
});

it("distinguishes native graph load, G/D updates and export in every locale", () => {
  for (const language of ["zh", "en", "ja"]) {
    const labels = labCopy(language).mobileTrainingStages;
    const stages = ["loading-graphs", "building-batch", "training-step", "exporting-model"]
      .map(mobileTrainStageKey);
    expect(stages.every(Boolean)).toBe(true);
    expect(new Set(stages.map((key) => key && labels[key])).size).toBe(4);
  }
  expect(mobileTrainStageKey("decode-slice")).toBeUndefined();
});
