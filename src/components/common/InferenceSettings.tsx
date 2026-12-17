import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "../../lib/invoke";
import { backendErrorMessage } from "../../lib/backendError";

type ScoreShape = "dynamic" | "fixedMiddle";
interface ScoreOptions {
  shape: ScoreShape;
  hotInt8: boolean;
  extraInt8: boolean;
  channelsLast: boolean;
  reuseSessions: boolean;
  trimSilence: boolean;
  tileTail: boolean;
}
const scoreToggles = ["hotInt8", "extraInt8", "channelsLast", "reuseSessions", "trimSilence", "tileTail"] as const;

interface Config {
  mode: string;
  threads: number;
  rvcLocalStatic: boolean;
  rvcHotInt8: boolean;
  rvcScore: ScoreOptions;
}
export function InferenceSettings({ blocked }: { blocked: boolean }) {
  const { t } = useTranslation();
  const [config, setConfig] = useState<Config | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  useEffect(() => { void invoke<Config>("get_android_inference_config").then(setConfig).catch((e) => setMessage(String(e))); }, []);
  return <section className="settings-section" style={{ marginTop: 16 }}>
    <h3 className="settings-section-title">{t("androidCpu.title")}</h3>
    <p className="settings-note">{t("androidCpu.help")}</p>
    {config && <>
      <label>{t("androidCpu.backend")} <select disabled={blocked || busy} value={config.mode} onChange={(e) => { setConfig({ ...config, mode: e.target.value }); setMessage(""); }}>
        {["auto", "xnnpack", "cpu", "legacy"].map((mode) => <option key={mode} value={mode}>{t(`androidCpu.${mode}`)}</option>)}
      </select></label>
      <label>{t("androidCpu.threads")} <select disabled={blocked || busy || config.mode === "legacy"} value={config.threads} onChange={(e) => { setConfig({ ...config, threads: Number(e.target.value) }); setMessage(""); }}>
        {[0, 1, 2, 4, 6, 8, 12, 16].map((count) => <option key={count} value={count}>{count || t("androidCpu.automaticThreads")}</option>)}
      </select></label>
      <h4>{t("androidCpu.scoreTitle")}</h4>
      <div className="settings-field">
        <label>{t("androidCpu.scoreShape")} <select disabled={blocked || busy} value={config.rvcScore.shape}
          onChange={(e) => { setConfig({ ...config, rvcScore: { ...config.rvcScore, shape: e.target.value as ScoreShape } }); setMessage(""); }}>
          <option value="dynamic">{t("androidCpu.scoreShapeDynamic")}</option>
          <option value="fixedMiddle">{t("androidCpu.scoreShapeFixed")}</option>
        </select></label>
      </div>
      {scoreToggles.map((key) => <div className="settings-field" key={key}>
        <label>
          <input type="checkbox" checked={config.rvcScore[key]} disabled={blocked || busy}
            onChange={(e) => { setConfig({ ...config, rvcScore: { ...config.rvcScore, [key]: e.target.checked } }); setMessage(""); }} />
          {t(`androidCpu.score.${key}`)}
        </label>
      </div>)}
      <p className="settings-note">{t("androidCpu.scoreHelp")}</p>
      <h4>{t("androidCpu.coverTitle")}</h4>
      <div className="settings-field">
        <label>
          <input type="checkbox" checked={config.rvcLocalStatic} disabled={blocked || busy}
            onChange={(e) => { setConfig({ ...config, rvcLocalStatic: e.target.checked }); setMessage(""); }} />
          {t("androidCpu.rvcLocalStatic")}
        </label>
      </div>
      <div className="settings-field">
        <label>
          <input type="checkbox" checked={config.rvcHotInt8} disabled={blocked || busy}
            onChange={(e) => { setConfig({ ...config, rvcHotInt8: e.target.checked }); setMessage(""); }} />
          {t("androidCpu.rvcHotInt8")}
        </label>
      </div>
      <p className="settings-note">{t("androidCpu.rvcAccelHelp")}</p>
      <button disabled={blocked || busy} onClick={() => {
        setBusy(true); setMessage("");
        void invoke("set_android_inference_config", { config }).then(() => setMessage(t("androidCpu.saved")))
          .catch((e) => setMessage(backendErrorMessage(e) ?? String(e))).finally(() => setBusy(false));
      }}>{t("androidCpu.apply")}</button>
    </>}
    {message && <p role="status" className="settings-note">{message}</p>}
  </section>;
}
