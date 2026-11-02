import type { StateCreator } from "zustand";
import { activityLogsEnabled, operationId, recordActivity, recordEdit } from "./log";

const silentAction = /^(get|has|is|snapshot|register)|^(setPlayhead|bumpSchedule|updateProgress|setNodeProgress)$/;
const continuousAction = /^(updateTrack|updateSegment|moveSegmentsBy|updateVocalNote|applyNoteEdits|updateLaneControl|setSegmentPitchDev|setSegmentParamCurve|setSegmentLaneLoudness|setVocalParams|selectNotes|selectSegments)$/;

/** Preserve return values/errors and store behavior; add names to edits that never cross IPC. */
export function withActionLog<T extends object>(scope: string, createState: StateCreator<T>): StateCreator<T> {
  return (set, get, api) => {
    const state = createState(set, get, api);
    const wrapped = { ...state };
    for (const key of Object.keys(state) as (keyof T & string)[]) {
      const original = state[key];
      if (typeof original !== "function" || silentAction.test(key)) continue;
      Object.assign(wrapped, { [key]: function(this: unknown, ...args: unknown[]) {
        if (!activityLogsEnabled()) return original.apply(this, args);
        const action = `${scope}.${key}`;
        const started = performance.now();
        try {
          const result: unknown = original.apply(this, args);
          if (result instanceof Promise) {
            const id = operationId();
            recordActivity("action", action, { id, phase: "start", args });
            return result.then(value => {
              recordActivity("action", action, { id, phase: "complete", elapsedMs: Math.round(performance.now() - started) });
              return value;
            }, error => {
              recordActivity("action", action, { id, phase: "failed", error }, "error");
              throw error;
            });
          }
          const details = { args, elapsedMs: Math.round(performance.now() - started) };
          if (continuousAction.test(key)) recordEdit(action, details, [action, ...args.slice(0, 2).filter(a => typeof a === "string")].join(":"));
          else recordActivity("action", action, { phase: "complete", ...details });
          return result;
        } catch (error) {
          recordActivity("action", action, { phase: "failed", args, error }, "error");
          throw error;
        }
      } });
    }
    return wrapped;
  };
}
