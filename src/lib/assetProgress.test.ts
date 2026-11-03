import { describe, expect, it } from "vitest";
import { assetFileState, assetPercent, terminalAssetStage, type AssetStatus } from "./assetProgress";
const pack: AssetStatus = { id: "aux-inference", fileCount: 2, missing: 1, totalBytes: 30, missingBytes: 10,
  downloading: true, files: [], progress: { pack: "aux-inference", stage: "verifying", file: "model.onnx", downloaded: 30, total: 30 } };
describe("model download presentation", () => {
  it("does not mark a transferred file installed before verification", () => {
    const file = { file: "model.onnx", size: 10, downloaded: 10, installed: false };
    expect(assetFileState(file, pack)).toBe("verifying");
    expect(assetFileState(file, { ...pack, downloading: false })).toBe("partial");
    expect(assetFileState({ ...file, installed: true }, pack)).toBe("installed");
  });
  it("distinguishes a missing file from resumable data", () => {
    expect(assetFileState({ file: "other", size: 10, downloaded: 0, installed: false }, pack)).toBe("missing");
    expect(assetFileState({ file: "other", size: 10, downloaded: 3, installed: false }, pack)).toBe("partial");
  });
  it("clamps partial and resumed byte counts safely", () => {
    expect(assetPercent(35, 30)).toBe(100); expect(assetPercent(-1, 30)).toBe(0);
    expect(assetPercent(1, 0)).toBe(0); expect(assetPercent(NaN, 30)).toBe(0);
    expect(assetPercent(15, 30)).toBe(50);
  });
  it("keeps verification in flight until the pack completes", () => {
    for (const s of ["starting", "download", "verifying", "file-done"]) expect(terminalAssetStage(s)).toBe(false);
    for (const s of ["done", "failed", "cancelled"]) expect(terminalAssetStage(s)).toBe(true);
  });
});
