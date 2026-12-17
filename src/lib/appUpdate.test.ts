import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(), open: vi.fn(), showConfirm: vi.fn(), showToast: vi.fn(),
  confirm: null as object | null,
  gh: { ghMirror: { type: "custom" as const, customUrl: "https://mirror.example" }, ghPresets: [] },
}));
vi.mock("./invoke", () => ({ invoke: mocks.invoke }));
vi.mock("./externalLinks", () => ({ openExternalUrl: mocks.open }));
vi.mock("../i18n", () => ({ default: { t: (key: string) => key } }));
vi.mock("../store/app", () => ({ useAppStore: { getState: () => ({
  confirm: mocks.confirm, showConfirm: mocks.showConfirm, showToast: mocks.showToast,
}) } }));
vi.mock("../store/msst-models", () => ({ useMsstModelStore: { getState: () => mocks.gh } }));

const update = { version: "0.12.4.2", releaseUrl: "https://github.com/Leskior/UtaiSynthesizerMobile/releases/tag/android-v0.12.4.2",
  downloadUrl: "https://github.com/Leskior/UtaiSynthesizerMobile/releases/download/android-v0.12.4.2/UtaiSynthesizer-0.12.4.2-arm64-v8a-release.apk" };

beforeEach(() => {
  vi.resetModules(); vi.clearAllMocks();
  const values = new Map<string, string>();
  vi.stubGlobal("localStorage", { getItem: (k: string) => values.get(k) ?? null,
    setItem: (k: string, v: string) => values.set(k, v) });
  mocks.confirm = null;
  mocks.invoke.mockResolvedValue(null);
  mocks.showConfirm.mockResolvedValue("later");
  mocks.open.mockResolvedValue(undefined);
});
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

describe("Android app updates", () => {
  it("defaults to checking on each launch through the configured mirror then direct", async () => {
    const api = await import("./appUpdate");
    expect(api.startupUpdateCheckEnabled()).toBe(true);
    await api.runAppUpdateCheck(true); await api.runAppUpdateCheck(true);
    expect(mocks.invoke).toHaveBeenCalledTimes(2);
    expect(mocks.invoke).toHaveBeenCalledWith("check_android_update", { ghRoutes: ["https://mirror.example", ""] });
    expect(mocks.showToast).not.toHaveBeenCalled();
  });
  it("persists the automatic opt-out while allowing manual checks", async () => {
    const api = await import("./appUpdate"); api.setStartupUpdateCheckEnabled(false);
    await api.runAppUpdateCheck(true); expect(mocks.invoke).not.toHaveBeenCalled();
    expect(api.startupUpdateCheckEnabled()).toBe(false);
    await api.runAppUpdateCheck(); expect(mocks.showToast).toHaveBeenCalledWith("androidUpdate.upToDate", "success");
  });
  it("keeps network errors silent at startup and reports manual failures", async () => {
    const api = await import("./appUpdate"); mocks.invoke.mockRejectedValue(new Error("offline"));
    await api.runAppUpdateCheck(true); expect(mocks.showToast).not.toHaveBeenCalled();
    await api.runAppUpdateCheck(); expect(mocks.showToast).toHaveBeenCalledWith("androidUpdate.failed", "error");
  });
  it("shares concurrent checks and opens the selected mirror APK only after confirmation", async () => {
    const api = await import("./appUpdate"); mocks.invoke.mockResolvedValue(update); mocks.showConfirm.mockResolvedValue("download");
    await Promise.all([api.runAppUpdateCheck(), api.runAppUpdateCheck()]);
    expect(mocks.invoke).toHaveBeenCalledTimes(1); expect(mocks.showConfirm).toHaveBeenCalledTimes(1);
    expect(mocks.open).toHaveBeenCalledWith(`https://mirror.example/${update.downloadUrl}`);
  });
  it("waits for recovery dialogs and does not open a download on Later", async () => {
    vi.useFakeTimers(); const api = await import("./appUpdate");
    mocks.invoke.mockResolvedValue(update); mocks.confirm = {};
    const check = api.runAppUpdateCheck(true); await vi.advanceTimersByTimeAsync(500);
    expect(mocks.showConfirm).not.toHaveBeenCalled(); mocks.confirm = null;
    await vi.advanceTimersByTimeAsync(250); await check;
    expect(mocks.showConfirm).toHaveBeenCalledTimes(1); expect(mocks.open).not.toHaveBeenCalled();
  });
  it("does not show a stale prompt after unmount or automatic opt-out during the request", async () => {
    const api = await import("./appUpdate"); const controller = new AbortController();
    mocks.invoke.mockImplementation(async () => { controller.abort(); return update; });
    await api.runAppUpdateCheck(true, controller.signal); expect(mocks.showConfirm).not.toHaveBeenCalled();
    mocks.invoke.mockImplementation(async () => { api.setStartupUpdateCheckEnabled(false); return update; });
    await api.runAppUpdateCheck(true); expect(mocks.showConfirm).not.toHaveBeenCalled();
  });
});
