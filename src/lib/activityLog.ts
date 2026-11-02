import { enableActivityLogs, flushFrontendLogs, recordActivity } from "./log";

let installed = false;

/** Install once, before React; active even when the log panel is closed. No text/key recording. */
export function installActivityLogging() {
  if (installed) return;
  installed = true;
  enableActivityLogs();
  recordActivity("lifecycle", "frontend.start", { userAgent: navigator.userAgent, language: navigator.language, viewport: [innerWidth, innerHeight] });
  for (const level of ["info", "warn", "error", "debug"] as const) {
    const original = console[level].bind(console);
    console[level] = (...args: unknown[]) => {
      original(...args);
      recordActivity("console", level, args, level);
    };
  }
  window.addEventListener("error", event => {
    const target = event.target;
    recordActivity("error", "window.error", event.error ?? {
      message: event.message, file: event.filename, line: event.lineno, column: event.colno,
      resource: target instanceof Element ? target.tagName : undefined,
    }, "error");
    void flushFrontendLogs();
  }, true);
  window.addEventListener("unhandledrejection", event => {
    recordActivity("error", "promise.unhandled", event.reason, "error");
    void flushFrontendLogs();
  });
  const describe = (target: EventTarget | null) => {
    const el = target instanceof Element ? target.closest("button,[role=button],.ctx-item,input,select,textarea,a") : null;
    if (!el) return null;
    return { tag: el.tagName, label: (el.getAttribute("aria-label") || el.getAttribute("title") || (el.matches("input,textarea") ? el.getAttribute("name") || el.className : el.textContent) || "").trim().slice(0, 120), class: String(el.className).slice(0, 120) };
  };
  document.addEventListener("click", event => {
    const control = describe(event.target);
    if (control) recordActivity("ui", "click", control);
  }, true);
  document.addEventListener("contextmenu", event => recordActivity("ui", "contextmenu", describe(event.target)), true);
  document.addEventListener("change", event => {
    const el = event.target;
    if (!(el instanceof HTMLInputElement || el instanceof HTMLSelectElement || el instanceof HTMLTextAreaElement)) return;
    const value = el instanceof HTMLInputElement && el.type === "checkbox" ? el.checked
      : el instanceof HTMLSelectElement || el instanceof HTMLInputElement && ["number", "range", "radio"].includes(el.type) ? el.value
      : { chars: el.value.length };
    recordActivity("ui", "change", { ...describe(el), value });
  }, true);
  document.addEventListener("keydown", event => {
    const el = event.target;
    if (el instanceof Element && el.closest("input,textarea,[contenteditable=true]")) return;
    if (!event.repeat && (event.ctrlKey || event.metaKey || [" ", "Delete", "Backspace", "Escape"].includes(event.key))) {
      recordActivity("ui", "shortcut", { key: event.key, ctrl: event.ctrlKey, shift: event.shiftKey, alt: event.altKey, meta: event.metaKey });
    }
  }, true);
  document.addEventListener("visibilitychange", () => {
    recordActivity("lifecycle", "visibility", { state: document.visibilityState });
    void flushFrontendLogs();
  });
  window.addEventListener("pagehide", () => { recordActivity("lifecycle", "pagehide"); void flushFrontendLogs(); });
  window.addEventListener("pageshow", () => recordActivity("lifecycle", "pageshow"));
  window.addEventListener("online", () => recordActivity("lifecycle", "network.online"));
  window.addEventListener("offline", () => recordActivity("lifecycle", "network.offline"));
}
