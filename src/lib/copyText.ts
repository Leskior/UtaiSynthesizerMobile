/** Clipboard API is optional in Android WebViews; retain a user-gesture fallback. */
export async function copyText(text: string): Promise<void> {
  try {
    if (navigator.clipboard?.writeText) { await navigator.clipboard.writeText(text); return; }
  } catch { /* Some WebViews expose the API but deny its permission. */ }
  const previous = document.activeElement as HTMLElement | null;
  const selection = window.getSelection();
  const ranges = selection ? Array.from({ length: selection.rangeCount }, (_, i) => selection.getRangeAt(i).cloneRange()) : [];
  const field = document.createElement("textarea");
  field.value = text;
  field.readOnly = true;
  field.style.cssText = "position:fixed;left:0;top:0;width:1px;height:1px;opacity:0;font-size:16px";
  document.body.append(field);
  try {
    field.focus({ preventScroll: true }); field.select();
    if (!document.execCommand("copy")) throw new Error("Clipboard copy unavailable");
  } finally {
    field.remove();
    previous?.focus({ preventScroll: true });
    if (selection) { selection.removeAllRanges(); ranges.forEach(range => selection.addRange(range)); }
  }
}
