import { create } from "zustand";
import { withActionLog } from "../lib/actionLog";

export type WorkspaceView = "arrange" | "editor" | "lab" | "more";

interface WorkspaceState {
  view: WorkspaceView;
  timelineTool: "navigate" | "edit";
  inspectorOpen: boolean;
  setView: (view: WorkspaceView) => void;
  setTimelineTool: (tool: "navigate" | "edit") => void;
  setInspectorOpen: (open: boolean) => void;
}

// Transient view state only: changing orientation never rewrites the project or editor heights.
export const useWorkspaceStore = create<WorkspaceState>(withActionLog("workspace", set => ({
  view: "arrange", timelineTool: "navigate", inspectorOpen: false,
  setView: view => set({ view }),
  setTimelineTool: timelineTool => set({ timelineTool }),
  setInspectorOpen: inspectorOpen => set({ inspectorOpen }),
})));
