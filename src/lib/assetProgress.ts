export interface AssetProgress {
  pack: string; stage: string; file: string; downloaded: number; total: number; error?: string | null;
}
export interface AssetFileStatus { file: string; size: number; downloaded: number; installed: boolean }
export interface AssetStatus {
  id: string; fileCount: number; missing: number; totalBytes: number; missingBytes: number;
  downloading: boolean; files: AssetFileStatus[]; progress?: AssetProgress | null;
}
export const terminalAssetStage = (stage: string) => ["done", "failed", "cancelled"].includes(stage);
export function assetPercent(downloaded: number, total: number): number {
  return total > 0 && Number.isFinite(downloaded) ? Math.max(0, Math.min(100, downloaded / total * 100)) : 0;
}
export function assetFileState(file: AssetFileStatus, pack: AssetStatus): string {
  if (file.installed) return "installed";
  if (pack.downloading && pack.progress?.file === file.file) return pack.progress.stage === "verifying" ? "verifying" : "download";
  return file.downloaded > 0 ? "partial" : "missing";
}
