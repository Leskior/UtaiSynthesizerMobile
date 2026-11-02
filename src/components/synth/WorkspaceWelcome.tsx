import { useTranslation } from "react-i18next";
import { useProjectStore } from "../../store/project";
import { addVocalToWorkspace, importWorkspaceAudio, openSegmentEditor } from "../../lib/workspaceActions";
import { openProjectFile } from "../../lib/project/projectFile";
import { importScoreFile } from "../../lib/vocal/import";
import { Icon } from "../common/Icon";

export function WorkspaceWelcome({ editor = false }: { editor?: boolean }) {
  const { t } = useTranslation();
  const tracks = useProjectStore(s => s.tracks);
  const parts = tracks.flatMap(track => track.segments.map(segment => ({ track, segment })));
  return <section className={`workspace-welcome${editor ? " editor-landing" : ""}`}>
    <div className="welcome-eyebrow"><span /> UTAI STUDIO <span className="mono">/ {editor ? "02" : "01"}</span></div>
    <div className="welcome-art" aria-hidden="true"><span /><span /><span /><span /><span /><span /><span /><span /><span /><span /><span /><span /></div>
    <h1>{t(editor ? "mobile.choosePart" : "mobile.welcomeTitle")}</h1>
    <p>{t(editor ? "mobile.choosePartHint" : "mobile.welcomeHint")}</p>
    {editor && parts.length > 0 && <div className="workspace-part-list">{parts.map(({ track, segment }) => <button key={segment.id} disabled={segment.loading} onClick={() => openSegmentEditor(track.id, segment.id)}><Icon name={segment.content.type === "notes" ? "note" : "audio"} /><span>{track.name}<small>{t(segment.content.type === "notes" ? "mobile.pianoRoll" : "workflow.title")}</small></span><Icon name="chevron" size={16} /></button>)}</div>}
    <div className="welcome-actions">
      <button className="welcome-primary" onClick={addVocalToWorkspace}><Icon name="note" /><span>{t("mobile.createVocal")}<small>{t("mobile.createVocalHint")}</small></span><Icon name="plus" size={18} /></button>
      <button onClick={() => void importWorkspaceAudio()}><Icon name="audio" /><span>{t("toolbar.importAudio")}<small>{t("mobile.importAudioHint")}</small></span><Icon name="plus" size={18} /></button>
    </div>
    <div className="welcome-secondary"><button onClick={() => void openProjectFile()}><Icon name="folder" size={16} />{t("menu.open")}</button><button onClick={() => void importScoreFile()}><Icon name="editor" size={16} />{t("menu.import")}</button></div>
    <span className="welcome-footnote">{t("mobile.welcomeFootnote")}</span>
  </section>;
}
