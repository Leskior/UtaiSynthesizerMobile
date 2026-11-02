import { beforeEach, describe, expect, it, vi } from "vitest";
const fixture = vi.hoisted(() => {
  const track = { id: "track", segments: [] };
  const state = { name: "工程", filePath: null as string | null, tracks: [track], tempo: 120, timeSignature: [4, 4], dirty: false, selectNotes: vi.fn() };
  return { state, track, invoke: vi.fn(), writable: vi.fn(), saveTarget: vi.fn(), markSaved: vi.fn() };
});
vi.mock("@tauri-apps/api/core", () => ({ invoke: fixture.invoke }));
vi.mock("../fileDialog", () => ({
  openSource: async (opts: { preserveUri?: boolean }) => opts.preserveUri ? "content://provider/document/original" : "/cache/picked/copy.usp",
  writableDocument: fixture.writable, saveTarget: fixture.saveTarget, destFileName: () => "新工程.usp",
}));
vi.mock("../../i18n", () => ({ default: { t: (key: string) => key } }));
vi.mock("../../store/project", () => ({ useProjectStore: { getState: () => fixture.state, setState: (s: object) => Object.assign(fixture.state, s) } }));
vi.mock("../../store/app", () => ({ useAppStore: { getState: () => ({ showToast: vi.fn(), showBanner: vi.fn(), clearSelection: vi.fn(), closeWorkflow: vi.fn(), closeVocalEditor: vi.fn() }) } }));
vi.mock("../../store/audio", () => ({ useAudioStore: { getState: () => ({ setPlaying: vi.fn() }), setState: vi.fn() } }));
vi.mock("../../store/history", () => ({ useHistoryStore: { getState: () => ({ reset: vi.fn(), markSaved: fixture.markSaved }) } }));
vi.mock("../../store/workflow", () => ({ useWorkflowStore: { getState: () => ({ executions: {} }), setState: vi.fn() } }));
vi.mock("../waveformCache", () => ({ clearWaveformCache: vi.fn() }));
vi.mock("../audio/playback", () => ({ stopPlayback: vi.fn(), clearBufferCache: vi.fn() }));
vi.mock("../workflow/nodeHistory", () => ({ clearNodeHistories: vi.fn() }));
vi.mock("../vocal/midiExtract", () => ({ cancelExtractionsForTeardown: vi.fn() }));
vi.mock("../clipboard", () => ({ clearClipboard: vi.fn() }));
vi.mock("../workflow/modelPathHeal", () => ({ healLoadedTrackAvatars: vi.fn() }));
vi.mock("./autosave", () => ({ hasUnsavedWork: () => false, isRecoveryPending: () => false, markAutosaveBaseline: vi.fn() }));
vi.mock("./bundle", () => ({
  parseLoadedBundle: () => ({ name: "工程", tracks: [fixture.track], tempo: 120, timeSignature: [4, 4] }),
  buildSaveBundle: () => ({ projectJson: "{\"changed\":true}", copies: [] }),
}));
import { openProjectFile, saveProjectFile } from "./projectFile";

beforeEach(() => {
  vi.clearAllMocks();
  Object.assign(fixture.state, { filePath: null, tracks: [fixture.track], dirty: false });
  fixture.writable.mockResolvedValue(true);
  fixture.invoke.mockImplementation(async (command) => command === "open_project_archive"
    ? { work_dir: "/cache/work", project_json: "{}" } : []);
});

describe("project save destinations", () => {
  it("opens through SAF, edits, and writes back to the original document", async () => {
    await openProjectFile();
    expect(fixture.state.filePath).toBe("content://provider/document/original");
    fixture.state.dirty = true;
    expect(await saveProjectFile()).toBe(true);
    expect(fixture.invoke).toHaveBeenCalledWith("save_project_archive", expect.objectContaining({ uspPath: "content://provider/document/original" }));
    expect(fixture.invoke.mock.calls.some(([, args]) => args?.uspPath === "/cache/picked/copy.usp")).toBe(false);
    expect(fixture.saveTarget).not.toHaveBeenCalled();
  });

  it("recovers from a revoked write grant with Save As, preserving the edited project", async () => {
    await openProjectFile();
    fixture.state.dirty = true;
    fixture.writable.mockResolvedValue(false);
    fixture.saveTarget.mockResolvedValue("content://provider/document/new");
    expect(await saveProjectFile()).toBe(true);
    expect(fixture.state.filePath).toBe("content://provider/document/new");
    expect(fixture.state.name).toBe("新工程");
  });

  it("keeps unsaved edits dirty if permission recovery is cancelled", async () => {
    await openProjectFile();
    fixture.state.dirty = true;
    fixture.writable.mockResolvedValue(false);
    fixture.saveTarget.mockResolvedValue(null);
    expect(await saveProjectFile()).toBe(false);
    expect(fixture.state.dirty).toBe(true);
    expect(fixture.state.filePath).toBe("content://provider/document/original");
    expect(fixture.invoke.mock.calls.some(([command]) => command === "save_project_archive")).toBe(false);
  });
});
