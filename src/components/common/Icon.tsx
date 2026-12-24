import type { CSSProperties } from "react";

const paths = {
  lab: "M2 11v2M6 8v8M10 4v16M14 7v10M18 9v6M22 11v2",
  down: "m6 9 6 6 6-6",
  export: "M12 15V3m-5 5 5-5 5 5M4 14v6h16v-6",
  help: "M9 8a3 3 0 1 1 4 3c-1 .4-1 1-1 2m0 3v.5M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0",
  arrange: "M4 5h16v4H4zM4 12h10v3H4zM4 18h14v2H4z",
  editor: "M4 4h16v16H4zM4 10h16M10 4v16M15 4v16M4 15h16",
  library: "M4 4h6v7H4zM14 4h6v7h-6zM4 15h6v5H4zM14 15h6v5h-6z",
  more: "M4 6h16M4 12h16M4 18h16",
  save: "M4 4h13l3 3v13H4zM8 4v6h8V4M8 20v-7h8v7",
  undo: "M9 5 4 10l5 5M4 10h9a6 6 0 0 1 6 6v3",
  redo: "m15 5 5 5-5 5M20 10h-9a6 6 0 0 0-6 6v3",
  plus: "M12 4v16M4 12h16",
  close: "m6 6 12 12M18 6 6 18",
  maximize: "M4 9V4h5m6 0h5v5m0 6v5h-5m-6 0H4v-5",
  restore: "M4 9h5V4m6 0v5h5m0 6h-5v5m-6 0v-5H4",
  back: "m14 5-7 7 7 7",
  settings: "M4 7h16M4 17h16M9 4v6M15 14v6",
  log: "M5 3h14v18H5zM8 8h8M8 12h8M8 16h5",
  hand: "M7 12V6a2 2 0 0 1 4 0v5-7a2 2 0 0 1 4 0v7-5a2 2 0 0 1 4 0v8c0 5-3 7-7 7-2 0-3-1-5-3l-3-4a2 2 0 0 1 3-2l2 2",
  select: "m5 3 14 10-7 1-3 7z",
  zoomIn: "M15 15l6 6M10 6v8M6 10h8M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0",
  zoomOut: "m15 15 6 6M6 10h8M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0",
  audio: "M4 10v4M8 6v12M12 3v18M16 6v12M20 10v4",
  note: "M9 17V5l10-2v12M9 7l10-2M9 17a3 2 0 1 1-6 0 3 2 0 0 1 6 0m10-2a3 2 0 1 1-6 0 3 2 0 0 1 6 0",
  nodes: "M3 9h5v6H3zM16 3h5v5h-5zM16 16h5v5h-5zM8 12h4m0-6v12m0-12h4m-4 12h4",
  folder: "M3 6h7l2 2h9v12H3z",
  chevron: "m9 5 7 7-7 7",
} as const;
export type IconName = keyof typeof paths;
export function Icon({ name, size = 20, style }: { name: IconName; size?: number; style?: CSSProperties }) {
  return <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.65" strokeLinecap="square" strokeLinejoin="miter" aria-hidden="true" style={style}><path d={paths[name]} /></svg>;
}
