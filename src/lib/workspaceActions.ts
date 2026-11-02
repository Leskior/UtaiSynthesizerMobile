import i18n from "../i18n";
import { useProjectStore } from "../store/project";
import { useAppStore } from "../store/app";
import { useWorkspaceStore } from "../store/workspace";
import { blankTrack } from "./trackFactory";
import { openSources } from "./fileDialog";
import { AUDIO_EXTENSIONS } from "./constants";
import { importAudioToNewTrack } from "./audio/import";
import { TimeAxis } from "./timeAxis";
import { useHistoryStore } from "../store/history";

export function addVocalToWorkspace() {
  const project = useProjectStore.getState();
  const track = blankTrack(crypto.randomUUID(), `${i18n.t("mobile.vocal")} ${project.tracks.filter(t => t.trackType === "vocal").length + 1}`, "vocal");
  const history = useHistoryStore.getState();
  history.beginTransaction();
  let id: string;
  try {
    project.addTrack(track);
    const axis = TimeAxis.global(...project.timeSignature);
    id = useProjectStore.getState().createVocalPart(track.id, 0, 4 * axis.ticksPerBarAt(0));
  } finally { history.commitTransaction(); }
  useAppStore.getState().setActiveTrack(track.id);
  useAppStore.getState().selectSegment(track.id, id);
  useAppStore.getState().openVocalEditor(id);
  useWorkspaceStore.getState().setView("editor");
}

export async function importWorkspaceAudio() {
  try {
    const files = await openSources({ filters: [{ name: "Audio", extensions: AUDIO_EXTENSIONS }] });
    for (const file of files ?? []) await importAudioToNewTrack(file, 0);
    if (files?.length) useWorkspaceStore.getState().setView("arrange");
  } catch (error) { useAppStore.getState().showToast(String(error), "error"); }
}

export function openSegmentEditor(trackId: string, segmentId: string) {
  const segment = useProjectStore.getState().tracks.find(t => t.id === trackId)?.segments.find(s => s.id === segmentId);
  if (!segment || segment.loading) return;
  const app = useAppStore.getState();
  app.setActiveTrack(trackId);
  app.selectSegment(trackId, segmentId);
  if (segment.content.type === "notes") app.openVocalEditor(segmentId);
  else app.openWorkflow(segmentId);
  useWorkspaceStore.getState().setView("editor");
}
