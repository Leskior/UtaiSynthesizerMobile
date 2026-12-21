import type { CSSProperties, ReactNode } from "react";

/** Equal-width single-choice controls. Keep this wrapper mounted while selection changes,
 * so the same indicator glides to the next slot instead of being recreated. */
export function SelectionTrack({ active, count, axis = "x", className, label, children }: {
  active: number;
  count: number;
  axis?: "x" | "y";
  className?: string;
  label?: string;
  children: ReactNode;
}) {
  return <div className={`selection-track${className ? ` ${className}` : ""}`} data-axis={axis}
    role={label ? "group" : undefined} aria-label={label}
    style={{ "--selection-index": active, "--selection-count": count } as CSSProperties}>
    {children}
    <div className="selection-rail" aria-hidden="true"><i className="selection-indicator" /></div>
  </div>;
}
