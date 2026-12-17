import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), showToast: vi.fn() }));
vi.mock("./invoke", () => ({ invoke: mocks.invoke }));
vi.mock("../i18n", () => ({ default: { t: (key: string) => key } }));
vi.mock("../store/app", () => ({ useAppStore: { getState: () => ({ showToast: mocks.showToast }) } }));
import { openExternalUrl, openHelpLink } from "./externalLinks";

beforeEach(() => { vi.resetAllMocks(); mocks.invoke.mockResolvedValue(undefined); });
afterEach(() => vi.unstubAllGlobals());

describe("external links on Android", () => {
  it.each([
    "https://github.com/Leskior/UtaiSynthesizerMobile",
    "https://github.com/Leskior/UtaiSynthesizerMobile/blob/main/docs/user-guide.zh-CN.md",
    "https://qun.qq.com/universal-share/share?ac=1&authKey=a%2Bb%3D&data=c_d-1",
    "https://discord.com/invite/p3fGh942fJ",
    "https://mirror.example/https://github.com/owner/repo/releases/download/v1/app.apk",
  ])("hands the original URL to the native resolver: %s", async (url) => {
    await openHelpLink(url);
    expect(mocks.invoke).toHaveBeenCalledExactlyOnceWith("android_open_external_url", { url });
    expect(mocks.showToast).not.toHaveBeenCalled();
  });

  it("reports a failed menu jump instead of silently closing the sheet", async () => {
    mocks.invoke.mockRejectedValue("No Activity found to handle Intent");
    await openHelpLink("https://qun.qq.com/universal-share/share?ac=1");
    expect(mocks.showToast).toHaveBeenCalledWith("help.openFailed", "error");
  });

  it("propagates native failure to callers that own their error UI", async () => {
    mocks.invoke.mockRejectedValue("No browser installed");
    await expect(openExternalUrl("https://example.com")).rejects.toBe("No browser installed");
  });

  it.each(["", "relative/path", "javascript:alert(1)", "file:///sdcard/document", "intent://app", "mailto:test@example.com"])(
    "rejects non-web destinations before invoking Android: %s", async (url) => {
      await expect(openExternalUrl(url)).rejects.toThrow();
      expect(mocks.invoke).not.toHaveBeenCalled();
    },
  );
});
