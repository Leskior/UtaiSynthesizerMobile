import { useEffect, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { Icon } from "./Icon";
import { useWorkspaceLayout } from "../../lib/useWorkspaceLayout";

/** A scrollable phone sheet / landscape side drawer; focus and Escape stay inside its lifetime. */
export function ActionSheet({ title, onClose, children, className = "" }: { title: string; onClose: () => void; children: ReactNode; className?: string }) {
  const { t } = useTranslation();
  const layout = useWorkspaceLayout();
  const ref = useRef<HTMLElement>(null);
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    ref.current?.focus();
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") { e.preventDefault(); e.stopImmediatePropagation(); closeRef.current(); }
      if (e.key === "Tab") {
        const items = [...(ref.current?.querySelectorAll<HTMLElement>('button:not(:disabled),input,select,textarea,[tabindex="0"]') ?? [])];
        const first = items[0], last = items[items.length - 1];
        if (e.shiftKey && (document.activeElement === first || document.activeElement === ref.current)) { e.preventDefault(); last?.focus(); }
        else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first?.focus(); }
      }
    };
    document.addEventListener("keydown", key, true);
    return () => { document.removeEventListener("keydown", key, true); if (previous?.isConnected) previous.focus(); };
  }, []);
  return createPortal(<div className={`action-sheet-backdrop ${className}`} data-sheet-position={layout.navigation === "bottom" ? "bottom" : "side"} onPointerDown={e => { if (e.target === e.currentTarget) onClose(); }}>
    <section className="action-sheet" role="dialog" aria-modal="true" aria-label={title} tabIndex={-1} ref={ref}>
      <div className="action-sheet-grip" />
      <header className="action-sheet-header"><h2>{title}</h2><button className="chrome-icon" aria-label={t("common.close")} onClick={onClose}><Icon name="close" /></button></header>
      <div className="action-sheet-content">{children}</div>
    </section>
  </div>, document.body);
}
