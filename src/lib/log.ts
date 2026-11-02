import { invoke } from "@tauri-apps/api/core";

export type LogLevel = "info" | "warn" | "error" | "debug";
type PendingLine = { level: LogLevel; message: string };
const session = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
let sequence = 0;
let enabled = false;
let pending: PendingLine[] = [];
let dropped = 0;
let timer: ReturnType<typeof setTimeout> | undefined;
let sending: Promise<void> | undefined;
const coalesced = new Map<string, { action: string; count: number; details: unknown }>();

/** Bound diagnostics before serialization: never traverse a model/PCM buffer or retain its data. */
export function logSummary(value: unknown, key = "", depth = 0): unknown {
  try { return summarizeValue(value, key, depth); } catch { return "[unserializable]"; }
}

function summarizeValue(value: unknown, key: string, depth: number): unknown {
  if (/password|secret|authorization|api.?key|access.?token|refresh.?token/i.test(key)) return "[redacted]";
  if (value == null || typeof value === "boolean" || typeof value === "number") return value;
  if (value instanceof Error) return { name: value.name, message: value.message.slice(0, 1000), stack: value.stack?.slice(0, 3000) };
  if (value instanceof ArrayBuffer) return { bytes: value.byteLength };
  if (ArrayBuffer.isView(value)) return { type: value.constructor.name, bytes: value.byteLength };
  if (/^(chunk|pcm|samples|projectJson|project_json|peaks|curve|notes)$/i.test(key)) {
    return { type: typeof value, length: typeof value === "string" || Array.isArray(value) ? value.length : undefined };
  }
  if (typeof value === "string") return value.length > 600 ? `${value.slice(0, 600)}… (${value.length} chars)` : value;
  if (typeof value === "function") return "[callback]";
  if (Array.isArray(value)) return { length: value.length, sample: depth < 3 ? value.slice(0, 3).map(v => logSummary(v, "", depth + 1)) : undefined };
  if (typeof value === "object") {
    if (depth >= 3) return "[object]";
    const result: Record<string, unknown> = {};
    for (const k of Object.keys(value).slice(0, 16)) {
      try { result[k] = logSummary((value as Record<string, unknown>)[k], k, depth + 1); }
      catch { result[k] = "[unreadable]"; }
    }
    return result;
  }
  return String(value).slice(0, 600);
}

export function enableActivityLogs() { enabled = true; }
export function activityLogsEnabled() { return enabled; }
export function operationId() { return `${session}:${++sequence}`; }

function schedule() {
  if (!timer) timer = setTimeout(() => { timer = undefined; void flushFrontendLogs(); }, 150);
}

/** Also used by pre-existing workflow error reporting. Logging never throws into product code. */
export function logToBackend(level: LogLevel, message: string) {
  try {
    if (!enabled) {
      void Promise.resolve(invoke("log_message", { level, message: message.slice(0, 8000) })).catch(() => {});
      return;
    }
    if (pending.length >= 500) { pending.shift(); dropped++; }
    pending.push({ level, message: message.slice(0, 8000) });
    schedule();
  } catch { /* diagnostics must never change the operation's result */ }
}

export function recordActivity(category: string, action: string, details?: unknown, level: LogLevel = "info") {
  enqueueActivity(category, action, logSummary(details), level);
}

function enqueueActivity(category: string, action: string, details: unknown, level: LogLevel = "info") {
  if (!enabled) return;
  try {
    const event = { session, event: ++sequence, at: new Date().toISOString(), category, action, details };
    let message = JSON.stringify(event);
    if (message.length > 7500) message = JSON.stringify({ ...event, details: { truncated: true, preview: message.slice(0, 6000) } });
    logToBackend(level, message);
  } catch { /* e.g. hostile/cyclic objects in a console call */ }
}

/** Slider/drag edits are grouped, including the last value, rather than logging every pointer frame. */
export function recordEdit(action: string, details: unknown, group = action) {
  if (!enabled) return;
  const old = coalesced.get(group);
  coalesced.set(group, { action, count: (old?.count ?? 0) + 1, details: logSummary(details) });
  schedule();
}

/** Drains frontend events before export/backgrounding. False means transport failed; events stay queued. */
export async function flushFrontendLogs(): Promise<boolean> {
  if (timer) { clearTimeout(timer); timer = undefined; }
  for (const entry of coalesced.values()) enqueueActivity("edit", entry.action, { count: entry.count, details: entry.details });
  coalesced.clear();
  if (timer) { clearTimeout(timer); timer = undefined; }
  if (sending) { await sending; return flushFrontendLogs(); }
  if (!pending.length && !dropped) return true;
  let ok = true;
  sending = (async () => {
    // Bounded work per flush; new events can keep arriving while the bridge is busy.
    let remaining = pending.length;
    while (remaining > 0 || dropped > 0) {
      const batch = pending.splice(0, Math.min(50, remaining));
      remaining -= batch.length;
      if (dropped) { batch.unshift({ level: "warn", message: `[logging] queue overflow: ${dropped} older frontend events dropped` }); dropped = 0; }
      let deadline: ReturnType<typeof setTimeout> | undefined;
      try {
        await Promise.race([
          invoke("log_frontend_events", { entries: batch }),
          new Promise((_, reject) => { deadline = setTimeout(() => reject(new Error("Log bridge timeout")), 2000); }),
        ]);
      }
      catch {
        const retry = [...batch, ...pending];
        dropped += Math.max(0, retry.length - 500);
        pending = retry.slice(-500);
        ok = false;
        break;
      } finally { if (deadline) clearTimeout(deadline); }
    }
  })();
  try { await sending; } finally { sending = undefined; }
  if (ok && pending.length) schedule();
  return ok;
}
