export type WorkspaceSize = "phone" | "tablet" | "wide";

/** CSS pixels, independent of physical screen density. Short landscape phones stay phones. */
export function workspaceLayout(width: number, height: number) {
  const size: WorkspaceSize = width < 600 || height < 500 ? "phone" : width < 1200 ? "tablet" : "wide";
  const portrait = height >= width;
  return {
    size, portrait,
    singlePane: size === "phone",
    navigation: size === "phone" && portrait ? "bottom" as const : "rail" as const,
    trackWidth: size === "phone" ? (portrait ? 116 : 144) : size === "tablet" ? 180 : 220,
  };
}
