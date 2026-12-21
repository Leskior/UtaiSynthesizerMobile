import { useTranslation } from "react-i18next";

// Short visible captions. Keep the full, localized action descriptions for assistive technology.
const captions = {
  zh: {
    preview: "试听", stop: "停止", waiting: "等待渲染", render: "渲染", busy: "渲染中", ready: "已就绪",
    voice: "参数", notes: "音符", grid: "网格", lanes: "参数与音素",
    hand: "移动", arrow: "选择", pen: "画音符", pitch: "音高", delete: "删除",
  },
  en: {
    preview: "Listen", stop: "Stop", waiting: "Waiting for audio", render: "Render", busy: "Rendering", ready: "Ready",
    voice: "Voice", notes: "Notes", grid: "Grid", lanes: "Parameters & phonemes",
    hand: "Pan", arrow: "Select", pen: "Draw", pitch: "Pitch", delete: "Erase",
  },
  ja: {
    preview: "試聴", stop: "停止", waiting: "レンダリング待ち", render: "合成", busy: "合成中", ready: "完了",
    voice: "設定", notes: "音符", grid: "グリッド", lanes: "パラメータと音素",
    hand: "移動", arrow: "選択", pen: "描画", pitch: "音高", delete: "削除",
  },
};

export function useControlLabels() {
  const { i18n } = useTranslation();
  const lang = i18n.language.split("-")[0];
  return lang === "zh" || lang === "ja" ? captions[lang] : captions.en;
}
