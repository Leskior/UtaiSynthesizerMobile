import { invoke as rawInvoke, type InvokeArgs, type InvokeOptions } from "@tauri-apps/api/core";
import { activityLogsEnabled, flushFrontendLogs, operationId, recordActivity } from "./log";
export { convertFileSrc } from "@tauri-apps/api/core";

// Polling, cache probes and byte transport must not drown out actual user operations.
const quiet = /^(get_|list_|start_rvc_mobile_|control_rvc_mobile_|materialize_uri$|asset_pack_status$|path_exists$|validate_lyrics$|log_message$|log_frontend_events$|export_audio_pcm_chunk|plugin:)/;

/** One production boundary for task start/result/duration. Arguments/results stay bounded. */
export async function invoke<T>(cmd: string, args?: InvokeArgs, options?: InvokeOptions): Promise<T> {
  const call = () => options !== undefined ? rawInvoke<T>(cmd, args, options)
    : args !== undefined ? rawInvoke<T>(cmd, args) : rawInvoke<T>(cmd);
  if (!activityLogsEnabled()) return call();
  const id = operationId();
  const started = performance.now();
  const noisy = quiet.test(cmd);
  if (!noisy) recordActivity("ipc", cmd, { id, phase: "start", args });
  try {
    if (cmd === "export_logs" && !await flushFrontendLogs()) throw new Error("LOG_FLUSH_FAILED");
    const result = await call();
    if (!noisy) recordActivity("ipc", cmd, { id, phase: "complete", elapsedMs: Math.round(performance.now() - started), result });
    return result;
  } catch (error) {
    if (!cmd.startsWith("log_") && !cmd.startsWith("get_logs") && cmd !== "get_recent_logs") {
      recordActivity("ipc", cmd, { id, phase: "failed", elapsedMs: Math.round(performance.now() - started), error }, "error");
    }
    throw error;
  }
}
