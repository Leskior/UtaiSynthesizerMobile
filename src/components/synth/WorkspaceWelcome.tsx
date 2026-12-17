import { useTranslation } from "react-i18next";
import { useProjectStore } from "../../store/project";
import { addVocalToWorkspace, importWorkspaceAudio, openSegmentEditor } from "../../lib/workspaceActions";
import { openProjectFile } from "../../lib/project/projectFile";
import { importScoreFile } from "../../lib/vocal/import";
import { Icon } from "../common/Icon";
import { useStudioLabels } from "../../i18n/studio";
import { useTimeAxis } from "../../store/project";
import { useAppStore } from "../../store/app";
import { formatBarBeat } from "../../lib/timeAxis";
import { useId } from "react";

// The lines share a score-like spine, then split into two intertwined voices.
function VoiceRibbon() {
  const id = useId();
  return <svg className="voice-ribbon" viewBox="0 0 360 128" fill="none" aria-hidden="true">
    <defs><linearGradient id={id} x1="0" x2="1" y1="0" y2="0">
      <stop stopColor="#5dddd4" stopOpacity="0"/><stop offset=".18" stopColor="#5dddd4"/>
      <stop offset=".51" stopColor="#65caf9"/><stop offset=".79" stopColor="#a88bff"/>
      <stop offset="1" stopColor="#a88bff" stopOpacity="0"/>
    </linearGradient></defs>
    <g stroke={`url(#${id})`}>
      {Array.from({ length: 23 }, (_, i) => <path key={i} strokeWidth={i % 6 === 0 ? 1.4 : .7} opacity={.38 + i / 40}
        d={`M0 68 C63 ${75-i},62 ${107-i*4},105 ${79-i*2.5} S156 ${32+i*4},186 ${54+i*2.4} S242 ${-52+i*7},274 ${54+i*1.8} S321 ${53-i*1.5},360 67`} />)}
    </g>
    <g fill="currentColor"><rect x="48" y="40" width="23" height="3"/><rect x="76" y="30" width="12" height="3"/><rect x="93" y="23" width="28" height="3"/></g>
    <g fill="#a78bfa"><rect x="259" y="107" width="25" height="3"/><rect x="289" y="99" width="16" height="3"/></g>
    <g className="ribbon-marker" fill="currentColor"><rect x="160" y="13" width="1" height="103" opacity=".56"/><path d="M156 13h9l-4.5 6z"/></g>
  </svg>;
}

export function PartList({ onPick }: { onPick?: () => void }) {
  const { t } = useTranslation();
  const tracks = useProjectStore(s => s.tracks);
  const axis = useTimeAxis();
  const current = useAppStore(s => s.vocalSegmentId ?? s.workflowSegmentId);
  return <div className="workspace-part-list">{tracks.flatMap(track => track.segments.map(segment =>
    <button key={segment.id} disabled={segment.loading} aria-current={current === segment.id}
      onClick={() => { openSegmentEditor(track.id, segment.id); onPick?.(); }}>
      <Icon name={segment.content.type === "notes" ? "note" : "audio"} />
      <span>{track.name}<small>{t(segment.content.type === "notes" ? "mobile.pianoRoll" : "workflow.title")} · {formatBarBeat(axis, segment.startTick)}</small></span>
      <Icon name="chevron" size={16} />
    </button>))}</div>;
}

export function WorkspaceWelcome({ editor = false }: { editor?: boolean }) {
  const { t } = useTranslation();
  const tracks = useProjectStore(s => s.tracks);
  const hasParts = tracks.some(track => track.segments.length);
  const labels = useStudioLabels();
  return <section className={`workspace-welcome${editor ? " editor-landing" : ""}`}>
    {!editor && <VoiceRibbon />}
    <h1>{editor ? hasParts ? t("mobile.choosePart") : labels.noParts : t("mobile.welcomeTitle")}</h1>
    <p>{editor ? hasParts ? t("mobile.choosePartHint") : labels.noPartsHint : t("mobile.welcomeHint")}</p>
    {editor && hasParts && <PartList />}
    <div className="welcome-actions">
      <button className="welcome-primary" onClick={addVocalToWorkspace}><Icon name="note" /><span>{t("mobile.createVocal")}<small>{t("mobile.createVocalHint")}</small></span><Icon name="plus" size={18} /></button>
      <button onClick={() => void importWorkspaceAudio()}><Icon name="audio" /><span>{t("toolbar.importAudio")}<small>{t("mobile.importAudioHint")}</small></span><Icon name="plus" size={18} /></button>
    </div>
    <div className="welcome-secondary"><button onClick={() => void openProjectFile()}><Icon name="folder" size={16} />{t("menu.open")}</button><button onClick={() => void importScoreFile()}><Icon name="editor" size={16} />{t("menu.import")}</button></div>
  </section>;
}
