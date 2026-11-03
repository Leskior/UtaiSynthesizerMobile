import { expect, it } from "vitest";
import { isAutoTuneModelError } from "./autoTuneFailure";
it("halts deterministic errors while allowing missing downloads to recover", () => {
  expect(isAutoTuneModelError("Non-zero status code returned while running Reshape node. Name:'node_view_8' input shape:{1,192}, requested shape:{32,1,192}")).toBe(true);
  expect(isAutoTuneModelError("AUTOTUNE_SHAPE: expected 12x6")).toBe(true);
  expect(isAutoTuneModelError("AUTOTUNE_NO_OUTPUT")).toBe(true);
  expect(isAutoTuneModelError("AUX_FILE_MISSING: autotune_a1.onnx")).toBe(false);
  expect(isAutoTuneModelError("DOWNLOAD_CANCELLED")).toBe(false);
});
