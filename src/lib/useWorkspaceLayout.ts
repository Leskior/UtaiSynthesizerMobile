import { useSyncExternalStore } from "react";
import { workspaceLayout } from "./workspaceLayout";

function subscribe(onChange: () => void) {
  window.addEventListener("resize", onChange);
  return () => window.removeEventListener("resize", onChange);
}
let logicalWidth = 0, logicalHeight = 0;
function snapshot() {
  const width = window.innerWidth, height = window.innerHeight;
  const element = document.activeElement;
  const typing = element instanceof HTMLElement && (element.matches('input:not([type=range]):not([type=checkbox]),textarea') || element.isContentEditable);
  // The Android keyboard shrinks the viewport. Keep the navigation/orientation while typing;
  // CSS dvh still lets the active sheet shrink and scroll above the keyboard.
  if (!(typing && width === logicalWidth && height < logicalHeight)) {
    logicalWidth = width; logicalHeight = height;
  }
  return `${logicalWidth},${logicalHeight}`;
}

export function useWorkspaceLayout() {
  const [width, height] = useSyncExternalStore(subscribe, snapshot).split(",").map(Number);
  return workspaceLayout(width!, height!);
}
