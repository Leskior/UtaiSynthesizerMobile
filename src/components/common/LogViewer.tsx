import { useEffect, useRef, useState } from "react";
import { invoke } from "../../lib/invoke";
import { useTranslation } from "react-i18next";
import { useLogStore, type LogEntry } from "../../store/logs";
import { useFloatingPanel } from "../../lib/useFloatingPanel";
import { loadSetting, saveSetting } from "../../lib/settings";
import { PanelResizeHandles } from "./PanelResizeHandles";
import { saveTarget } from "../../lib/fileDialog";
import { useAppStore } from "../../store/app";
import { backendErrorMessage } from "../../lib/backendError";
import "./LogViewer.css";
import { copyText } from "../../lib/copyText";

/** S67 readability: the log body font is user-adjustable (A- / A+), persisted. */
const FONT_MIN = 9;
const FONT_MAX = 16;
const FONT_DEFAULT = 12;

const LEVEL_FILTERS = ["ALL", "ERROR", "WARN", "INFO", "DEBUG"] as const;
const LEVEL_KEY: Record<string, string> = {
  ALL: "all", ERROR: "error", WARN: "warn", INFO: "info", DEBUG: "debug",
};

export function LogViewer({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const { entries, logDir, startPolling, stopPolling } = useLogStore();
  const [exporting, setExporting] = useState(false);
  const [filter, setFilter] = useState<string>("ALL");
  const [search, setSearch] = useState("");
  const [autoScroll, setAutoScroll] = useState(true);
  const listRef = useRef<HTMLDivElement>(null);
  const { style, startDrag, startResize } = useFloatingPanel({
    storageKey: "utai.logViewerRect",
    initial: () => ({ x: 128, y: 108, w: 480, h: Math.round(window.innerHeight * 0.6) }),
    minW: 360,
    minH: 240,
  });
  const [fontSize, setFontSize] = useState(() => loadSetting("utai.logFontSize", FONT_DEFAULT));
  const bumpFont = (d: number) =>
    setFontSize((f) => {
      const n = Math.min(FONT_MAX, Math.max(FONT_MIN, f + d));
      saveSetting("utai.logFontSize", n);
      return n;
    });

  useEffect(() => {
    startPolling();
    return () => stopPolling();
  }, [startPolling, stopPolling]);

  useEffect(() => {
    if (autoScroll && listRef.current) {
      listRef.current.scrollTop = listRef.current.scrollHeight;
    }
  }, [entries.length, autoScroll]);

  const filtered = entries.filter((e) => {
    if (filter !== "ALL" && e.level !== filter) return false;
    if (search && !e.message.toLowerCase().includes(search.toLowerCase()) &&
        !e.module.toLowerCase().includes(search.toLowerCase())) return false;
    return true;
  });

  const handleCopy = () => {
    const text = filtered
      .map((e) => `[${e.timestamp}] ${e.level} ${e.module}: ${e.message}`)
      .join("\n");
    void copyText(text).then(() => {
      useAppStore.getState().showBanner(t("log.copied"), "info");
    }).catch(e => useAppStore.getState().showToast(String(e), "error"));
  };

  const exportLogs = async () => {
    setExporting(true);
    try {
      const dest = await saveTarget({ defaultName: `utai-logs-${new Date().toISOString().replace(/[:.]/g, "-")}.zip`, filters: [{ name: "ZIP", extensions: ["zip"] }] });
      if (dest) {
        await invoke("export_logs", { dest });
        useAppStore.getState().showBanner(t("log.exported"), "save");
      }
    } catch (e) { useAppStore.getState().showToast(backendErrorMessage(e) ?? String(e), "error"); }
    finally { setExporting(false); }
  };

  const handleScroll = () => {
    if (!listRef.current) return;
    const { scrollTop, scrollHeight, clientHeight } = listRef.current;
    setAutoScroll(scrollHeight - scrollTop - clientHeight < 40);
  };

  return (
    <aside className="log-viewer" style={style}>
      <div className="panel-header" onPointerDown={startDrag}>
        <span className="panel-title">{t("log.title")}</span>
        <button className="panel-close" onClick={onClose}>X</button>
      </div>

      <div className="log-toolbar">
        <div className="log-filters">
          {LEVEL_FILTERS.map((lvl) => (
            <button
              key={lvl}
              className={filter === lvl ? "active" : ""}
              onClick={() => setFilter(lvl)}
            >
              {t(`log.${LEVEL_KEY[lvl]}`)}
            </button>
          ))}
        </div>
        <input
          type="text"
          className="log-search"
          placeholder={t("log.search")}
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        <button className="log-copy-btn log-icon-btn" onClick={() => bumpFont(-1)} title={t("log.fontSmaller")}>
          <ZoomIcon plus={false} />
        </button>
        <button className="log-copy-btn log-icon-btn" onClick={() => bumpFont(1)} title={t("log.fontLarger")}>
          <ZoomIcon plus />
        </button>
        <button className="log-copy-btn" onClick={handleCopy} title={t("log.copyTitle")}>
          {t("log.copy")}
        </button>
      </div>

      <div className="log-entries" ref={listRef} onScroll={handleScroll} style={{ fontSize }}>
        {filtered.map((entry, i) => (
          <LogLine key={i} entry={entry} />
        ))}
        {filtered.length === 0 && (
          <div className="log-empty">{t("log.empty")}</div>
        )}
      </div>

      <div className="log-footer">
        <span className="log-count mono">{filtered.length} / {entries.length}</span>
        <span className="log-dir" title={logDir}>{t("log.recentHint")}</span>
        <button
          className="log-copy-btn log-open-btn"
          disabled={exporting}
          onClick={() => void exportLogs()}
          title={t("android.exportLogs")} aria-label={t("android.exportLogs")}
        >
          {t(exporting ? "log.exporting" : "android.exportLogs")}
        </button>
      </div>
      <PanelResizeHandles start={startResize} />
    </aside>
  );
}

/** Magnifier +/- for the font-size buttons (§user: reads as "zoom", not "append text"). */
function ZoomIcon({ plus }: { plus: boolean }) {
  return (
    <svg width="11" height="11" viewBox="0 0 12 12" aria-hidden="true">
      <circle cx="5" cy="5" r="3.6" fill="none" stroke="currentColor" />
      <path d="M7.8 7.8 L11 11" stroke="currentColor" />
      <path d="M3.4 5 H6.6" stroke="currentColor" />
      {plus && <path d="M5 3.4 V6.6" stroke="currentColor" />}
    </svg>
  );
}

function LogLine({ entry }: { entry: LogEntry }) {
  const levelClass = `log-level-${entry.level.toLowerCase()}`;
  const time = entry.timestamp.split("T")[1]?.substring(0, 12) ?? "";
  const display = displayLogEntry(entry);

  return (
    <div className={`log-line ${levelClass}`}>
      <span className="log-time" title={entry.timestamp}>{time}</span>
      <span className={`log-lvl ${levelClass}`}>{entry.level.charAt(0)}</span>
      <span className="log-module">{display.module}</span>
      <span className="log-msg" title={entry.message}>{display.message}</span>
    </div>
  );
}

/** The panel is narrow on a phone; the ZIP/copy retain the original event and correlation fields. */
function displayLogEntry(entry: LogEntry): { module: string; message: string } {
  if (entry.message.startsWith("[UI] {")) {
    try {
      const event = JSON.parse(entry.message.slice(5));
      if (typeof event.category === "string" && typeof event.action === "string") {
        const details = event.details ?? {};
        const content = details.details ?? details;
        const args = content.args?.sample ?? content.args;
        const extra = args !== undefined ? JSON.stringify(args)
          : details.error ? JSON.stringify(details.error)
          : details.label ?? (event.category === "console" || event.category === "error" ? JSON.stringify(details) : "");
        const elapsed = details.elapsedMs !== undefined ? ` (${details.elapsedMs}ms)` : "";
        const count = details.count > 1 ? ` ×${details.count}` : "";
        return { module: event.category, message: `#${event.event} ${event.action} ${details.phase ?? ""}${elapsed}${count} ${extra}`.trim() };
      }
    } catch { /* old/unstructured frontend messages remain readable verbatim */ }
  }
  return entry;
}
