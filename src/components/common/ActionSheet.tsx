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
  const drag = useRef<{y: number; pointer: number} | null>(null);
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  const dismiss = () => {
    const sheet = ref.current;
    if (!sheet || sheet.dataset.closing) return;
    if (matchMedia('(prefers-reduced-motion: reduce)').matches || !sheet.animate) {
      closeRef.current();
      return;
    }
    sheet.dataset.closing = 'true';
    const target = layout.navigation === 'bottom' ? 'translateY(100%)' : 'translateX(100%)';
    const anim = sheet.animate([{ transform: getComputedStyle(sheet).transform }, { transform:target }],
      { duration:165, easing:'cubic-bezier(.4,0,.8,.5)', fill:'forwards' });
    sheet.parentElement?.animate([{ opacity:1 }, { opacity:0 }], { duration:165, fill:'forwards' });
    anim.onfinish = () => { if (sheet.isConnected) closeRef.current(); };
  };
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
  return createPortal(<div className={`action-sheet-backdrop ${className}`} data-sheet-position={layout.navigation === "bottom" ? "bottom" : "side"} onClick={e => { if (e.target === e.currentTarget) dismiss(); }}>
    <section className="action-sheet" role="dialog" aria-modal="true" aria-label={title} tabIndex={-1} ref={ref}>
      <div className="action-sheet-grip" aria-hidden="true"
        onPointerDown={e => {
          if (!e.isPrimary) return;
          drag.current = {y:e.clientY, pointer:e.pointerId};
          e.currentTarget.setPointerCapture(e.pointerId);
        }}
        onPointerMove={e => {
          if (drag.current?.pointer !== e.pointerId || !ref.current) return;
          ref.current.style.transform = `translateY(${Math.max(0,e.clientY-drag.current.y)}px)`;
        }}
        onPointerUp={e => {
          if (drag.current?.pointer !== e.pointerId) return;
          if (e.clientY - drag.current.y > 64) dismiss();
        }}
        onLostPointerCapture={e => {
          if (drag.current?.pointer !== e.pointerId) return;
          drag.current = null;
          const sheet = ref.current;
          if (!sheet || sheet.dataset.closing) return;
          if (!matchMedia('(prefers-reduced-motion: reduce)').matches)
            sheet.animate([{ transform:sheet.style.transform }, { transform:'none' }], { duration:190, easing:'ease-out' });
          sheet.style.transform = '';
        }} />
      <header className="action-sheet-header"><h2>{title}</h2><button className="chrome-icon" aria-label={t("common.close")} onClick={dismiss}><Icon name="close" /></button></header>
      <div className="action-sheet-content">{children}</div>
    </section>
  </div>, document.body);
}
