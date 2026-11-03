import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { useAppStore } from "../../store/app";
import { clampScroll, scrollbarGeometry, scrollForDrag } from "../../lib/scrollbar";
import "./HScrollbar.css";
import { usePointerDrag } from "../../lib/usePointerDrag";

interface ViewProps {
  scrollX: number;
  totalWidth: number;
  viewWidth: number;
  onChange: (x: number) => void;
}

/** Shared by arrangement and note editor. Pointer capture keeps touch drags alive
 * outside the bar, without a synthesized click jumping again on release. */
export function HScrollbarView({ scrollX, totalWidth, viewWidth, onChange }: ViewProps) {
  const { t } = useTranslation();
  const drag = useRef<{ id: number; x: number; scroll: number; width: number } | null>(null);
  const { maxScroll, thumbRatio } = scrollbarGeometry(totalWidth, viewWidth, 0);
  const currentScroll = clampScroll(scrollX, maxScroll);
  const thumbLeft = maxScroll > 0 ? currentScroll / maxScroll * (1 - thumbRatio) * 100 : 0;

  const startDrag = usePointerDrag<HTMLDivElement>({
    start: (e) => {
      if (maxScroll <= 0) return false;
      const rect = e.currentTarget.getBoundingClientRect();
      const { travel } = scrollbarGeometry(totalWidth, viewWidth, rect.width);
      const onThumb = (e.target as HTMLElement).closest(".hscrollbar-thumb");
      const startScroll = onThumb ? currentScroll
        : scrollForDrag(0, e.clientX - rect.left - rect.width * thumbRatio / 2, maxScroll, travel);
      drag.current = { id: e.pointerId, x: e.clientX, scroll: startScroll, width: rect.width };
      if (!onThumb) onChange(startScroll);
    },
    move: (e) => {
      const start = drag.current;
      if (!start) return;
      const { travel } = scrollbarGeometry(totalWidth, viewWidth, start.width);
      onChange(scrollForDrag(start.scroll, e.clientX - start.x, maxScroll, travel));
    },
    end: () => { drag.current = null; },
  });

  return <div
    className="hscrollbar-track"
    role="scrollbar"
    tabIndex={maxScroll > 0 ? 0 : -1}
    aria-label={t("horizontalScroll")}
    aria-orientation="horizontal"
    aria-valuemin={0}
    aria-valuemax={Math.round(maxScroll)}
    aria-valuenow={currentScroll}
    onPointerDown={startDrag}
    onKeyDown={(e) => {
      const step = Math.max(1, Math.round(viewWidth / 10));
      const next = { ArrowLeft: currentScroll - step, ArrowRight: currentScroll + step,
        PageUp: currentScroll - viewWidth, PageDown: currentScroll + viewWidth,
        Home: 0, End: maxScroll }[e.key];
      if (next === undefined) return;
      e.preventDefault(); e.stopPropagation(); onChange(clampScroll(next, maxScroll));
    }}
  >
    <div className="hscrollbar-thumb" style={{ left: `${thumbLeft}%`, width: `${thumbRatio * 100}%` }} />
  </div>;
}

export function HScrollbar(props: Omit<ViewProps, "scrollX">) {
  const scrollX = useAppStore((s) => s.scrollX);
  return <HScrollbarView scrollX={scrollX} {...props} />;
}
