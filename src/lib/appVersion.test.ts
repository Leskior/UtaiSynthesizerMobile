import { expect, it, vi } from "vitest";
vi.mock("@tauri-apps/api/app", () => ({ getVersion: vi.fn().mockResolvedValue("0.12.4+android.1") }));
import { displayAppVersion, getAppVersion } from "./appVersion";

it("uses the Android revision in the UI while preserving legacy versions", async () => {
  expect(await getAppVersion()).toBe("0.12.4.1");
  expect(displayAppVersion("0.12.4+android.10")).toBe("0.12.4.10");
  expect(displayAppVersion("0.12.4")).toBe("0.12.4");
  expect(displayAppVersion("0.12.4.1")).toBe("0.12.4.1");
});
