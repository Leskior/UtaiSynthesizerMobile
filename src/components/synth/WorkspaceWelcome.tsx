import { useTranslation } from "react-i18next";
import { useProjectStore } from "../../store/project";
import { addVocalToWorkspace, importWorkspaceAudio, openSegmentEditor } from "../../lib/workspaceActions";
import { openProjectFile } from "../../lib/project/projectFile";
import { importScoreFile } from "../../lib/vocal/import";
import { Icon } from "../common/Icon";
import { useTimeAxis } from "../../store/project";
import { useAppStore } from "../../store/app";
import { formatBarBeat } from "../../lib/timeAxis";
import { useEffect, useId, useRef, useSyncExternalStore } from "react";

const ribbonMedia = "(prefers-reduced-motion: no-preference) and (min-height: 500px)";
const ribbonMotionAllowed = () => window.matchMedia(ribbonMedia).matches;
function subscribeRibbonMotion(onChange: () => void) {
  const media = window.matchMedia(ribbonMedia);
  media.addEventListener("change", onChange);
  return () => media.removeEventListener("change", onChange);
}

// Move the curves' control points in phase from left to right, not the entire image.
// The outer ends stay anchored and every line shares the same wave with a small variation.
function ribbonPath(i: number, phase?: number) {
  const y = (base: number, x: number, strength: number) => phase === undefined ? base : (
    base + strength * Math.sin(phase - x / 66 + (i - 11) * .018)
    + strength * .18 * Math.sin(2 * phase - x / 33 - i * .024)
  ).toFixed(2);
  return `M0 68 C63 ${y(75-i,63,5)},62 ${y(107-i*4,62,7)},105 ${y(79-i*2.5,105,10)} S156 ${y(32+i*4,156,13)},186 ${y(54+i*2.4,186,12)} S242 ${y(-52+i*7,242,21)},274 ${y(54+i*1.8,274,8)} S321 ${y(53-i*1.5,321,5)},360 67`;
}

const ribbonLines = Array.from({ length: 23 }, (_, i) => {
  const motion = Array.from({ length: 25 }, (_, frame) => ({ d: `path("${ribbonPath(i, (frame % 24) * Math.PI / 12)}")` }));
  return { still: ribbonPath(i), motion };
});

function VoiceRibbon({ active }: { active: boolean }) {
  const id = useId();
  const linesRef = useRef<SVGGElement>(null);
  const animate = useSyncExternalStore(subscribeRibbonMotion, ribbonMotionAllowed, () => false) && active;
  useEffect(() => {
    const lines = linesRef.current;
    if (!animate || !lines || !CSS.supports("d", 'path("M0 0 L1 1")')) return;
    const animations = ribbonLines.map(({ motion }, i) =>
      lines.children.item(i)?.animate(motion, { duration: 8400, iterations: Infinity }));
    return () => animations.forEach(animation => animation?.cancel());
  }, [animate]);
  return <svg className="voice-ribbon" viewBox="0 0 360 128" fill="none" aria-hidden="true">
    <defs><linearGradient id={id} x1="0" x2="1" y1="0" y2="0">
      <stop stopColor="#5dddd4" stopOpacity="0"/><stop offset=".18" stopColor="#5dddd4"/>
      <stop offset=".51" stopColor="#65caf9"/><stop offset=".79" stopColor="#a88bff"/>
      <stop offset="1" stopColor="#a88bff" stopOpacity="0"/>
    </linearGradient></defs>
    <g ref={linesRef} stroke={`url(#${id})`}>
      {ribbonLines.map(({ still }, i) => <path key={i} strokeWidth={i % 6 === 0 ? 1.4 : .7} opacity={.38 + i / 40} d={still} />)}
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

export function WorkspaceWelcome({ active }: { active: boolean }) {
  const { t } = useTranslation();
  return <section className="workspace-welcome">
    <VoiceRibbon active={active} />
    <h1>{t("mobile.welcomeTitle")}</h1>
    <p>{t("mobile.welcomeHint")}</p>
    <div className="welcome-actions">
      <button className="welcome-primary" onClick={addVocalToWorkspace}><Icon name="note" /><span>{t("mobile.createVocal")}<small>{t("mobile.createVocalHint")}</small></span><Icon name="plus" size={18} /></button>
      <button onClick={() => void importWorkspaceAudio()}><Icon name="audio" /><span>{t("toolbar.importAudio")}<small>{t("mobile.importAudioHint")}</small></span><Icon name="plus" size={18} /></button>
    </div>
    <div className="welcome-secondary"><button onClick={() => void openProjectFile()}><Icon name="folder" size={16} />{t("menu.open")}</button><button onClick={() => void importScoreFile()}><Icon name="editor" size={16} />{t("menu.import")}</button></div>
  </section>;
}
