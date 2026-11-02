// System documents on Android. Keep document identity separate
// from materialized input paths: projects must save back to the original URI.
import { invoke } from "./invoke";

export function isAndroid(): boolean {
  if (typeof window === "undefined") return false;
  return (window as unknown as { __UTAI_ANDROID__?: boolean }).__UTAI_ANDROID__ === true
    || (typeof navigator !== "undefined" && navigator.userAgent.includes("Android"));
}

interface PickedDocument { uri: string; name: string; persisted: boolean }
interface Filters { name: string; extensions: string[] }
interface OpenOptions {
  title?: string;
  filters?: Filters[];
  directory?: boolean;
  /** Readers that already support URIs (projects) retain the original save destination. */
  preserveUri?: boolean;
}
const displayNames = new Map<string, string>();
export function destFileName(dest: string): string {
  const known = displayNames.get(dest);
  if (known) return known;
  const segment = dest.replace(/^.*[\\/]/, "");
  if (!dest.startsWith("content://")) return segment;
  try { return decodeURIComponent(segment).replace(/^.*[\\/:]/, ""); }
  catch { return segment; }
}

function cancelled(error: unknown): boolean {
  return /file picker cancel(?:led|ed)/i.test(String(error));
}
async function pick(mode: "open" | "save" | "tree", opts: OpenOptions & { multiple?: boolean; name?: string }): Promise<PickedDocument[]> {
  const result = await invoke<{ files: PickedDocument[] }>("android_document_picker", {
    mode, multiple: opts.multiple ?? false, name: opts.name ?? "",
    extensions: opts.filters?.flatMap((f) => f.extensions) ?? [],
  });
  for (const doc of result.files) displayNames.set(doc.uri, doc.name);
  return result.files;
}

export async function saveTarget(opts: { title?: string; defaultName: string; filters?: Filters[] }): Promise<string | null> {
  try {
    return (await pick("save", { ...opts, name: opts.defaultName }))[0]?.uri ?? null;
  } catch (e) { if (cancelled(e)) return null; throw e; }
}

export async function openSource(opts: OpenOptions): Promise<string | null> {
  if (opts.directory) return openDestDir(opts);
  try {
    {
      const doc = (await pick("open", opts))[0];
      if (!doc) return null;
      return opts.preserveUri ? doc.uri : materializeUri(doc.uri, doc.name);
    }
  } catch (e) { if (cancelled(e)) return null; throw e; }
}

export async function openSources(opts: OpenOptions): Promise<string[] | null> {
  if (opts.directory) { const dir = await openDestDir(opts); return dir ? [dir] : null; }
  try {
    {
      const docs = await pick("open", { ...opts, multiple: true });
      if (!docs.length) return null;
      // One selection has one directory. Preserve original basenames and sibling relationships,
      // including model.json, model.f0.onnx and vocoder mel_filters NPY references.
      const group = `batch-${Date.now()}-${Math.random().toString(36).slice(2)}`;
      const names = new Set<string>();
      for (const doc of docs) {
        if (names.has(doc.name)) throw new Error("PICK_DUPLICATE_NAME: " + doc.name);
        names.add(doc.name);
      }
      const paths: string[] = [];
      for (const doc of docs) {
        if (opts.preserveUri) paths.push(doc.uri);
        else paths.push(await materializeUri(doc.uri, doc.name, group));
      }
      return paths;
    }
  } catch (e) { if (cancelled(e)) return null; throw e; }
}

async function materializeUri(uri: string, name: string, group?: string): Promise<string> {
  return invoke<string>("materialize_uri", { uri, suggestedName: name, group: group ?? null });
}

/** Pick a model and its sidecars together, preserving original names. */
export async function openModelSource(opts: { title?: string; extensions: string[] }): Promise<string | null> {
  const files = await openSources({ title: opts.title, filters: [{ name: "Model and companion files", extensions: [...opts.extensions, "json", "yaml", "yml", "npy"] }] });
  if (!files) return null;
  const model = files.find((p) => opts.extensions.includes(p.split(".").pop()?.toLowerCase() ?? "") && !p.endsWith(".f0.onnx"));
  if (!model) throw new Error("MODEL_PRIMARY_REQUIRED");
  return model;
}

export async function openDestDir(opts: { title?: string }): Promise<string | null> {
  try { return (await pick("tree", opts))[0]?.uri ?? null; }
  catch (e) { if (cancelled(e)) return null; throw e; }
}

/** Validate the original Android save document before overwriting. Read-only/lost grants use Save As. */
export async function writableDocument(uri: string): Promise<boolean> {
  const info = await invoke<{ exists: boolean; writable: boolean; name: string }>("android_document_info", { uri });
  if (info.name) displayNames.set(uri, info.name);
  return info.exists && info.writable;
}
