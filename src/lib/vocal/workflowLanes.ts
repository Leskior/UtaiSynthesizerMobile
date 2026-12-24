import type { ProcessedOutput, Segment, Track, Workflow } from "../../types/project";
import { VOCAL_LANE_ID } from "../constants";

export function isDryVocalLane(output: ProcessedOutput) {
  return output.laneId === VOCAL_LANE_ID;
}

/** Use render metadata, not media paths (a project bundle can relocate every file). */
export function vocalSourceKey(segment: Segment): string | undefined {
  if (segment.content.type !== "notes") return undefined;
  const dry = segment.processedOutputs?.find(o => isDryVocalLane(o) && !o.loading && o.audioPath);
  if (!dry?.renderedSig) return undefined;
  return JSON.stringify([dry.renderedSig, dry.windowSig ?? "", dry.offsetMs ?? 0, segment.durationTicks]);
}

export function vocalGraphKey(graph: Workflow) {
  const outputNodes = new Set(graph.nodes.filter(n => n.nodeType === "output").map(n => n.id));
  const nodes = graph.nodes.filter(n => !outputNodes.has(n.id)).map(n => JSON.stringify([n.id, n.nodeType,
    Object.entries(n.params ?? {}).filter(([k]) => k !== "stemLabels").sort(([a], [b]) => a.localeCompare(b))])).sort();
  const edges = graph.connections.filter(e => !outputNodes.has(e.toNode))
    .map(e => JSON.stringify([e.fromNode, e.fromPort, e.toNode, e.toPort])).sort();
  return JSON.stringify([nodes, edges]);
}

export function vocalWorkflowKey(segment: Segment, graph = segment.workflow): string | undefined {
  const dry = vocalSourceKey(segment);
  return dry && graph ? JSON.stringify([dry, vocalGraphKey(graph)]) : undefined;
}

/** The dry stem is never deleted by graph operations and is the fallback until a wet stem is ready.
 * Wet and dry must never play together; wet stems from an older bake/window are not audible. */
export function audibleSegmentLanes(track: Track, segment: Segment, allowWet = true): ProcessedOutput[] {
  const outputs = segment.processedOutputs ?? [];
  if (segment.content.type !== "notes") return track.playOriginal ? [] : outputs.filter(o => !o.loading);
  if (allowWet && !track.playOriginal) {
    const key = vocalWorkflowKey(segment);
    if (key) {
      const wet = outputs.filter(o => !o.loading && !isDryVocalLane(o) && o.vocalSourceKey === key);
      if (wet.length) return wet;
    }
  }
  return outputs.filter(o => !o.loading && isDryVocalLane(o));
}

export function visibleSegmentLanes(segment: Segment): ProcessedOutput[] {
  const outputs = segment.processedOutputs ?? [];
  if (segment.content.type !== "notes") return outputs;
  const key = vocalWorkflowKey(segment);
  return outputs.filter(o => isDryVocalLane(o) || (key !== undefined && o.vocalSourceKey === key));
}
