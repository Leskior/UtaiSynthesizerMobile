const EDGE_FADE_SECONDS = 0.005;
const STOP_FADE_SECONDS = 0.008;

export function createPlaybackContext(): AudioContext {
  // Give Android's audio output more time to supply samples under load.
  return /Android/i.test(navigator.userAgent)
    ? new AudioContext({ latencyHint: 0.06 })
    : new AudioContext();
}

export interface PlaybackEnvelope {
  node: GainNode;
  start: number;
  attackEnd: number;
  releaseStart: number;
  end: number;
}

export function createPlaybackEnvelope(
  ctx: BaseAudioContext,
  start: number,
  duration = Infinity,
  releaseSeconds = EDGE_FADE_SECONDS,
): PlaybackEnvelope {
  const node = ctx.createGain();
  const end = start + duration;
  const attackEnd = start + Math.min(EDGE_FADE_SECONDS, duration / 2);
  const releaseStart = end - Math.min(releaseSeconds, duration / 2);
  node.gain.setValueAtTime(0, start);
  if (attackEnd > start) node.gain.linearRampToValueAtTime(1, attackEnd);
  if (Number.isFinite(end) && end > start) {
    if (releaseStart > attackEnd) node.gain.setValueAtTime(1, releaseStart);
    node.gain.linearRampToValueAtTime(0, end);
  }
  return { node, start, attackEnd, releaseStart, end };
}

/** Fade a playing source from its instantaneous gain, or cancel it before it starts. */
export function releasePlaybackSource(source: AudioScheduledSourceNode, envelope: PlaybackEnvelope): void {
  const now = source.context.currentTime;
  if (now <= envelope.start) {
    source.stop(now);
    return;
  }
  if (now >= envelope.end) return;
  const stopAt = Math.min(now + STOP_FADE_SECONDS, envelope.end);
  const gain = envelope.node.gain;
  // Anchor the new ramp to the envelope's exact value at the interruption.
  let level = 1;
  if (now < envelope.attackEnd) level = (now - envelope.start) / (envelope.attackEnd - envelope.start);
  else if (now > envelope.releaseStart) level = (envelope.end - now) / (envelope.end - envelope.releaseStart);
  gain.cancelScheduledValues(now);
  gain.setValueAtTime(level, now);
  gain.linearRampToValueAtTime(0, stopAt);
  source.stop(stopAt);
}
