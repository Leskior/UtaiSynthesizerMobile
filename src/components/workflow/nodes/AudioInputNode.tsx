import type { NodeProps } from "@xyflow/react";
import { NodeShell } from "./NodeShell";
import { useAppStore } from "../../../store/app";
import { useProjectStore } from "../../../store/project";
import { useTranslation } from "react-i18next";

export function AudioInputNode(_props: NodeProps) {
  const { t } = useTranslation();
  const id = useAppStore(s => s.workflowSegmentId);
  const isVocal = useProjectStore(s => s.tracks.some(track => track.segments.some(seg => seg.id === id && seg.content.type === "notes")));
  return (
    <NodeShell label={isVocal ? t("workflow.vocalInput") : "Audio In"} icon="[IN]" color="#60a5fa" inputs={0} outputs={1}>
      <span style={{ fontSize: "10px", color: "var(--text-muted)" }}>{isVocal ? t("workflow.vocalInputDescription") : "Segment audio source"}</span>
    </NodeShell>
  );
}
