import { create } from "zustand";
import { invoke } from "../lib/invoke";

export interface LogEntry {
  seq: number;
  timestamp: string;
  level: string;
  module: string;
  message: string;
}

interface LogStore {
  entries: LogEntry[];
  logDir: string;
  polling: boolean;
  lastTimestamp: string;
  lastSeq: number;

  fetchRecent: () => Promise<void>;
  fetchNew: () => Promise<void>;
  fetchLogDir: () => Promise<void>;
  startPolling: () => void;
  stopPolling: () => void;
  clear: () => void;
}

let pollInterval: ReturnType<typeof setInterval> | null = null;
let fetching = false;

export const useLogStore = create<LogStore>((set, get) => ({
  entries: [],
  logDir: "",
  polling: false,
  lastTimestamp: "",
  lastSeq: 0,

  fetchRecent: async () => {
    if (fetching) return;
    fetching = true;
    try {
      const logs = await invoke<LogEntry[]>("get_recent_logs", { count: 500 });
      const last = logs.length > 0 ? logs[logs.length - 1]!.timestamp : "";
      set({ entries: logs, lastTimestamp: last, lastSeq: logs[logs.length - 1]?.seq ?? 0 });
    } catch {
      // ignore
    } finally { fetching = false; }
  },

  fetchNew: async () => {
    const { lastSeq } = get();
    if (fetching) return;
    if (!lastSeq) {
      return get().fetchRecent();
    }
    fetching = true;
    try {
      const newLogs = await invoke<LogEntry[]>("get_logs_since", { afterSeq: lastSeq });
      if (newLogs.length > 0) {
        set((s) => {
          const combined = [...s.entries, ...newLogs];
          const trimmed = combined.length > 2000 ? combined.slice(-2000) : combined;
          return {
            entries: trimmed,
            lastTimestamp: newLogs[newLogs.length - 1]!.timestamp,
            lastSeq: newLogs[newLogs.length - 1]!.seq,
          };
        });
      }
    } catch {
      // ignore
    } finally { fetching = false; }
  },

  fetchLogDir: async () => {
    try {
      const dir = await invoke<string>("get_log_file_path");
      set({ logDir: dir });
    } catch {
      // ignore
    }
  },

  startPolling: () => {
    if (pollInterval) return;
    get().fetchRecent();
    get().fetchLogDir();
    pollInterval = setInterval(() => get().fetchNew(), 1000);
    set({ polling: true });
  },

  stopPolling: () => {
    if (pollInterval) {
      clearInterval(pollInterval);
      pollInterval = null;
    }
    set({ polling: false });
  },

  clear: () => set({ entries: [], lastTimestamp: "", lastSeq: 0 }),
}));
