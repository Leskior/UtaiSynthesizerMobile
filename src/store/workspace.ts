import { create } from "zustand";
import { withActionLog } from "../lib/actionLog";

interface WorkspaceState {
  view: "arrange" | "editor";
  moreOpen: boolean;
  timelineTool: "navigate" | "edit";
  inspectorOpen: boolean;
  setView: (view: "arrange" | "editor") => void;
  setMoreOpen: (open: boolean) => void;
  setTimelineTool: (tool: "navigate" | "edit") => void;
  setInspectorOpen: (open: boolean) => void;
}

// Transient view state only: changing orientation never rewrites the project or editor heights.
export const useWorkspaceStore = create<WorkspaceState>(withActionLog("workspace", set => ({
  view: "arrange", moreOpen: false, timelineTool: "navigate", inspectorOpen: false,
  setView: view => set({ view }),
  setMoreOpen: moreOpen => set({ moreOpen }),
  setTimelineTool: timelineTool => set({ timelineTool }),
  setInspectorOpen: inspectorOpen => set({ inspectorOpen }),
})));
