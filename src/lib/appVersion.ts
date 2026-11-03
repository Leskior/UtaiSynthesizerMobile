import { getVersion } from "@tauri-apps/api/app";

/** Cargo/Tauri's SemVer metadata carries the independent Android revision. */
export function displayAppVersion(version: string): string {
  return version.replace(/^(\d+\.\d+\.\d+)\+android\.(\d+)$/, "$1.$2");
}
export async function getAppVersion(): Promise<string> {
  return displayAppVersion(await getVersion());
}
