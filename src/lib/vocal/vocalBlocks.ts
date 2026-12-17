import type { ScoreTriple } from "./vocalRender";

export const VOCAL_FRAME_MS = 20;
// Keep at least 160 ms of real rest on both sides of a new render boundary.
const SAFE_REST_FRAMES = 16;

export interface VocalScoreInput {
  triples: ScoreTriple[];
  f0Cents: number[];
  f0Voiced: number[];
  loudnessEnv: number[];
  formantEnv: number[];
}

export interface VocalRenderBlock extends VocalScoreInput {
  startFrame: number;
  endFrame: number;
  key: string;
}

export interface VocalBlockAudio {
  path: string;
  durationMs: number;
  peaks: number[];
  peak?: number;
}

/** Split only at the middle of a long explicit rest. Breaths, ties, transitions and consecutive
 * sung notes stay together. All frame-domain tracks come from the original, quantized score. */
export function planVocalBlocks(score: VocalScoreInput, voiceKey: string): VocalRenderBlock[] {
  const blocks: VocalRenderBlock[] = [];
  let triples: ScoreTriple[] = [];
  let startFrame = 0;
  let frame = 0;
  let hasVoice = false;
  const frameSlice = (lane: number[]) => lane.slice(startFrame, frame);
  const close = () => {
    if (hasVoice) {
      const input = {
        triples,
        f0Cents: frameSlice(score.f0Cents),
        f0Voiced: frameSlice(score.f0Voiced),
        loudnessEnv: frameSlice(score.loudnessEnv),
        formantEnv: frameSlice(score.formantEnv),
      };
      // Store the full dependency representation so a hash collision cannot return stale sound.
      const key = JSON.stringify([voiceKey, input]);
      blocks.push({ ...input, key, startFrame, endFrame: frame });
    }
    startFrame = frame;
    triples = [];
    hasVoice = false;
  };
  let lastNonRest = score.triples.length - 1;
  while (lastNonRest >= 0 && score.triples[lastNonRest]?.lyric === "R") lastNonRest--;
  for (const [index, triple] of score.triples.entries()) {
    if (triple.lyric === "R" && triple.frames >= SAFE_REST_FRAMES && hasVoice && index < lastNonRest) {
      const left = Math.floor(triple.frames / 2);
      triples.push({ ...triple, frames: left });
      frame += left;
      close();
      triples.push({ ...triple, frames: triple.frames - left });
      frame += triple.frames - left;
    } else {
      triples.push(triple);
      hasVoice ||= triple.lyric !== "R";
      frame += triple.frames;
    }
  }
  close();
  return blocks;
}
