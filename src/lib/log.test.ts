import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createStore } from "zustand/vanilla";

const raw = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke: raw, convertFileSrc: (s: string) => s }));

beforeEach(() => { vi.resetModules(); vi.useFakeTimers(); raw.mockReset(); raw.mockResolvedValue(undefined); });
afterEach(() => { vi.clearAllTimers(); vi.useRealTimers(); });

async function setup() {
  const log = await import("./log");
  log.enableActivityLogs();
  const { invoke } = await import("./invoke");
  return { ...log, invoke };
}

function lines() {
  return raw.mock.calls.filter(([cmd]) => cmd === "log_frontend_events").flatMap(([, args]) => args.entries as { message: string; level: string }[]);
}

describe("activity diagnostics", () => {
  it("keeps command arguments/results intact, records matching start and completion IDs", async () => {
    const { invoke, flushFrontendLogs } = await setup();
    const args = { path: "中文.wav" }; const result = { duration_ms: 1000 };
    raw.mockImplementation(async cmd => cmd === "load_audio_file" ? result : undefined);
    expect(await invoke("load_audio_file", args)).toBe(result);
    expect(raw.mock.calls[0]).toEqual(["load_audio_file", args]);
    await flushFrontendLogs();
    const events = lines().map(x => JSON.parse(x.message));
    expect(events.map(e => e.details.phase)).toEqual(["start", "complete"]);
    expect(events[0].details.id).toBe(events[1].details.id);
    expect(events[0].details.args.path).toBe("中文.wav");
    expect(events[1].details.elapsedMs).toBeGreaterThanOrEqual(0);
  });

  it("logs failures even when callers catch them, and rethrows the same error", async () => {
    const { invoke, flushFrontendLogs } = await setup(); const failure = new Error("provider disappeared");
    raw.mockImplementation(async cmd => { if (cmd === "save_project_archive") throw failure; });
    await expect(invoke("save_project_archive")).rejects.toBe(failure);
    await flushFrontendLogs();
    expect(lines().some(x => x.level === "error" && x.message.includes("provider disappeared"))).toBe(true);
  });

  it("coalesces frequent edits with their last values, and flushes before export starts", async () => {
    const { recordEdit, invoke } = await setup();
    for (let i = 0; i < 100; i++) recordEdit("project.setVolume", { value: i });
    await invoke("export_logs", { dest: "content://test" });
    const event = lines().map(x => JSON.parse(x.message)).find(x => x.category === "edit");
    expect(event.details.count).toBe(100);
    expect(event.details.details.value).toBe(99);
    expect(raw.mock.calls.findIndex(([cmd]) => cmd === "log_frontend_events")).toBeLessThan(raw.mock.calls.findIndex(([cmd]) => cmd === "export_logs"));
  });

  it("retains events on bridge failure and prevents exporting a misleading incomplete bundle", async () => {
    const { invoke, flushFrontendLogs } = await setup();
    raw.mockRejectedValueOnce(new Error("bridge unavailable"));
    await expect(invoke("export_logs", { dest: "content://test" })).rejects.toThrow("LOG_FLUSH_FAILED");
    expect(raw.mock.calls.some(([cmd]) => cmd === "export_logs")).toBe(false);
    raw.mockResolvedValue(undefined);
    await flushFrontendLogs();
    expect(lines().some(x => x.message.includes("LOG_FLUSH_FAILED"))).toBe(true);
  });

  it("caps an offline queue, announces dropped events, never logs PCM chunks", async () => {
    const { recordActivity, invoke, flushFrontendLogs } = await setup();
    for (let i = 0; i < 700; i++) recordActivity("ui", "test", { i });
    await invoke("export_audio_pcm_chunk_b64", { chunk: "DO_NOT_LOG_PCM" });
    await flushFrontendLogs();
    expect(lines()).toHaveLength(501);
    expect(lines()[0]!.message).toContain("200 older frontend events dropped");
    expect(JSON.stringify(lines())).not.toContain("DO_NOT_LOG_PCM");
  });

  it("summarizes large/cyclic values and redacts credentials without throwing", async () => {
    const { logSummary, recordActivity, flushFrontendLogs } = await setup();
    const big = { password: "private", pcm: new Float32Array(100000), chunk: "audio".repeat(1000) };
    expect(logSummary(big)).toEqual({ password: "[redacted]", pcm: { type: "Float32Array", bytes: 400000 }, chunk: { type: "string", length: 5000 } });
    const cyclic: Record<string, unknown> = {}; cyclic.self = cyclic;
    recordActivity("test", "cycle", cyclic);
    await flushFrontendLogs();
    expect(() => JSON.parse(lines()[0]!.message)).not.toThrow();
  });

  it("preserves Zustand mutations, synchronous return values and async error identity", async () => {
    const { flushFrontendLogs } = await setup(); const { withActionLog } = await import("./actionLog");
    const error = new Error("task failed");
    interface State { value: number; setValue: (n: number) => number; fail: () => Promise<never> }
    const store = createStore<State>(withActionLog<State>("project", set => ({
      value: 0, setValue: n => { set({ value: n }); return n + 1; }, fail: async () => { throw error; },
    })));
    expect(store.getState().setValue(5)).toBe(6);
    expect(store.getState().value).toBe(5);
    await expect(store.getState().fail()).rejects.toBe(error);
    await flushFrontendLogs();
    expect(lines().some(x => x.message.includes("project.setValue"))).toBe(true);
    expect(lines().map(x=>JSON.parse(x.message)).find(x=>x.action==='project.setValue').details.args.sample).toEqual([5]);
    expect(lines().some(x => x.level === "error" && x.message.includes("task failed"))).toBe(true);
  });

  it("records discrete operations separately while coalescing continuous slider edits", async () => {
    const { flushFrontendLogs } = await setup(); const { withActionLog } = await import("./actionLog");
    interface State { addTrack: (id: string) => void; updateTrack: (id: string, n: number) => void }
    const store = createStore<State>(withActionLog<State>("project", () => ({ addTrack: () => {}, updateTrack: () => {} })));
    store.getState().addTrack("one");store.getState().addTrack("two");
    for (let i=0;i<30;i++)store.getState().updateTrack("one",i);
    await flushFrontendLogs();
    const events=lines().map(x=>JSON.parse(x.message));
    expect(events.filter(x=>x.action==='project.addTrack')).toHaveLength(2);
    expect(events.find(x=>x.action==='project.updateTrack').details.count).toBe(30);
  });

  it("bounds a hung log bridge instead of leaving export waiting forever", async () => {
    const { recordActivity, flushFrontendLogs } = await setup();
    raw.mockImplementation(() => new Promise(() => {}));
    recordActivity('ui','test');
    const flushed=flushFrontendLogs();
    await vi.advanceTimersByTimeAsync(2000);
    expect(await flushed).toBe(false);
  });

  it("polls by sequence so two entries with the same timestamp both reach the panel", async () => {
    await setup();
    const { useLogStore }=await import('../store/logs');
    const entry={seq:1,timestamp:'2026-11-02T22:00:00.000',level:'INFO',module:'test',message:'one'};
    raw.mockResolvedValueOnce([entry]);
    await useLogStore.getState().fetchRecent();
    raw.mockResolvedValueOnce([{...entry,seq:2,message:'two'}]);
    await useLogStore.getState().fetchNew();
    expect(raw).toHaveBeenLastCalledWith('get_logs_since',{afterSeq:1});
    expect(useLogStore.getState().entries.map(e=>e.message)).toEqual(['one','two']);
  });
});
