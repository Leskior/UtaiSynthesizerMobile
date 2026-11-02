import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
import { destFileName, openSource, openSources, openModelSource, openDestDir, saveTarget, writableDocument } from "./fileDialog";

const document = (name: string, id: number) => ({ uri: `content://provider/document/${id}`, name, persisted: true });
beforeEach(() => { vi.clearAllMocks(); vi.stubGlobal("window", { __UTAI_ANDROID__: true }); });
afterEach(() => vi.unstubAllGlobals());

describe("Android document identity and provider names", () => {
  it("retains the original project URI rather than saving to a cached input copy", async () => {
    const doc = document("中文工程.usp", 123);
    mocks.invoke.mockResolvedValue({ files: [doc] });
    expect(await openSource({ preserveUri: true })).toBe(doc.uri);
    expect(destFileName(doc.uri)).toBe("中文工程.usp");
    expect(mocks.invoke).toHaveBeenCalledTimes(1);
  });

  it("materializes numeric provider URIs using DISPLAY_NAME, not a guessed extension", async () => {
    const doc = document("人声.flac", 42);
    mocks.invoke.mockImplementation(async (command) => command === "android_document_picker"
      ? { files: [doc] } : "/cache/picked/人声.flac");
    expect(await openSource({})).toBe("/cache/picked/人声.flac");
    expect(mocks.invoke).toHaveBeenLastCalledWith("materialize_uri", { uri: doc.uri, suggestedName: doc.name, group: null });
  });

  it("keeps an ONNX model, configuration and mel filterbank together under their original names", async () => {
    const docs = [document("voice.json", 1), document("voice.onnx", 2), document("mel.npy", 3)];
    mocks.invoke.mockImplementation(async (command, args) => command === "android_document_picker"
      ? { files: docs } : `/cache/picked/${args.group}/${args.suggestedName}`);
    const model = await openModelSource({ extensions: ["onnx"] });
    expect(model).toMatch(/\/voice\.onnx$/);
    const copies = mocks.invoke.mock.calls.filter(([cmd]) => cmd === "materialize_uri").map(([, args]) => args);
    expect(copies.map((a) => a.suggestedName)).toEqual(["voice.json", "voice.onnx", "mel.npy"]);
    expect(new Set(copies.map((a) => a.group)).size).toBe(1);
    expect(copies[0].group).toMatch(/^batch-/);
  });

  it("rejects colliding names before copying either selected file", async () => {
    mocks.invoke.mockResolvedValue({ files: [document("model.json", 1), document("model.json", 2)] });
    await expect(openSources({})).rejects.toThrow("PICK_DUPLICATE_NAME");
    expect(mocks.invoke).toHaveBeenCalledTimes(1);
  });

  it("returns the actual selected tree URI rather than a VM shared path", async () => {
    const tree = { ...document("Music", 1), uri: "content://provider/tree/primary%3AMusic" };
    mocks.invoke.mockResolvedValue({ files: [tree] });
    expect(await openDestDir({})).toBe(tree.uri);
    expect(mocks.invoke).toHaveBeenCalledWith("android_document_picker", expect.objectContaining({ mode: "tree" }));
  });

  it("treats cancellation as no selection for open, multi-open, tree and save", async () => {
    mocks.invoke.mockResolvedValue({ files: [] });
    expect(await openSource({})).toBeNull();
    expect(await openSources({})).toBeNull();
    expect(await openDestDir({})).toBeNull();
    expect(await saveTarget({ defaultName: "song.wav" })).toBeNull();
    expect(mocks.invoke.mock.calls.every(([cmd]) => cmd === "android_document_picker")).toBe(true);
  });

  it.each([{ exists: false, writable: false }, { exists: true, writable: false }])(
    "does not claim deleted, inaccessible or read-only documents can be overwritten: %j", async (info) => {
      mocks.invoke.mockResolvedValue({ ...info, name: "song.usp" });
      expect(await writableDocument("content://provider/document/42")).toBe(false);
    },
  );
});
