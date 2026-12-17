import { useTranslation } from "react-i18next";

const labels = {
  zh: { lab: "训练", labTitle: "声音训练", labHint: "数据预处理与 RVC 训练预览", project: "项目", tools: "工具与帮助", back: "返回工作区", start: "开始创作", parts: "片段", shortcuts: "常用操作", preview: "预览", select: "切换片段", noParts: "还没有可编辑的片段", noPartsHint: "新建人声片段，或导入音频和曲谱。", export: "导出", learn: "指南与社区" },
  en: { lab: "Train", labTitle: "Voice training", labHint: "Preview preprocessing and RVC training", project: "Project", tools: "Tools & help", back: "Back to workspace", start: "Create", parts: "Clips", shortcuts: "Quick actions", preview: "Preview", select: "Switch clip", noParts: "No clips yet", noPartsHint: "Create a vocal clip or import audio or a score.", export: "Export", learn: "Guide & community" },
  ja: { lab: "学習", labTitle: "音声学習", labHint: "前処理と RVC 学習をプレビュー", project: "プロジェクト", tools: "ツールとヘルプ", back: "作業画面に戻る", start: "制作を始める", parts: "パート", shortcuts: "よく使う操作", preview: "プレビュー", select: "パートを切り替え", noParts: "パートがありません", noPartsHint: "歌声パートを作るか、音声や楽譜を読み込みます。", export: "書き出し", learn: "ガイドとコミュニティ" },
};

export function useStudioLabels() {
  const { i18n } = useTranslation();
  return labels[i18n.language as keyof typeof labels] ?? labels.en;
}

export function useSettingsLabels() {
  const { i18n } = useTranslation();
  if (i18n.language === "zh") return ["通用", "资源下载", "推理", "存储"];
  if (i18n.language === "ja") return ["一般", "素材", "推論", "保存先"];
  return ["General", "Assets", "Inference", "Storage"];
}
