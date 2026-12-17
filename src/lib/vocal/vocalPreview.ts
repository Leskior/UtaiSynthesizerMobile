import type { VocalReadyRegion } from "./vocalRender";

interface PreviewCallbacks {
  regions: () => readonly VocalReadyRegion[];
  durationMs: () => number;
  readAudio: (path: string) => Promise<AudioBuffer>;
  render: (positionMs: number) => Promise<boolean>;
  position: (positionMs: number, waiting: boolean) => void;
  finished: () => void;
  failed: (error: unknown) => void;
}

/** Preview the available vocal audio on the shared AudioContext, freezing the cursor at the
 * first missing note. Ready regions are read again before scheduling any decoded buffer. */
export function playVocalPreview(context: AudioContext, startMs: number, callbacks: PreviewCallbacks): () => void {
  let cursor = startMs;
  let frame = 0;
  let stopped = false;
  let rendering = false;
  let loadingPath: string | undefined;
  let loaded: { path: string; buffer: AudioBuffer } | undefined;
  let playing: { fromMs: number; untilMs: number; time: number; source?: AudioBufferSourceNode; region?: VocalReadyRegion } | undefined;

  const stop = () => {
    if (stopped) return;
    stopped = true;
    cancelAnimationFrame(frame);
    playing?.source?.stop();
    callbacks.finished();
  };
  const fail = (error: unknown) => {
    if (stopped) return;
    callbacks.failed(error);
    stop();
  };
  const tick = () => {
    if (stopped) return;
    const regions = callbacks.regions();
    const duration = callbacks.durationMs();
    if (playing) {
      const now = context.currentTime;
      const previous = cursor;
      cursor = Math.min(playing.untilMs, playing.fromMs + Math.max(0, now - playing.time) * 1000);
      const heard = playing.region;
      const stillCurrent = heard && regions.some((region) => region.startMs === heard.startMs
        && region.endMs === heard.endMs && region.audio?.path === heard.audio?.path
        && region.sourceOffsetMs === heard.sourceOffsetMs);
      const unexpectedAudio = !heard && regions.find((region) => region.endMs > previous
        && (region.audio ? region.startMs : region.firstVoiceMs) < cursor);
      if (unexpectedAudio) {
        const onset = unexpectedAudio.audio ? unexpectedAudio.startMs : unexpectedAudio.firstVoiceMs;
        cursor = Math.max(previous, onset);
      }
      if (cursor >= playing.untilMs || (heard && !stillCurrent) || unexpectedAudio) {
        if (heard && !stillCurrent) playing.source?.stop();
        playing = undefined;
      }
    }
    if (cursor >= duration) { stop(); return; }
    const missing = regions.find((region) => !region.audio && region.endMs > cursor
      && region.firstVoiceMs < duration);
    if (!rendering && missing) {
      rendering = true;
      void callbacks.render(Math.max(cursor, missing.firstVoiceMs)).then((ok) => {
        rendering = false;
        if (!ok) stop();
      }).catch(fail);
    }
    let waiting = false;
    if (!playing) {
      const region = regions.find((item) => cursor >= item.startMs && cursor < item.endMs);
      const next = regions.find((item) => item.startMs > cursor);
      if (loadingPath !== region?.audio?.path) loadingPath = undefined;
      if (region?.audio) {
        const path = region.audio.path;
        if (loaded?.path === path) {
          const { buffer } = loaded;
          const untilMs = Math.min(duration, region.endMs);
          const offset = ((region.sourceOffsetMs ?? 0) + cursor - region.startMs) / 1000;
          const length = Math.min((untilMs - cursor) / 1000, buffer.duration - offset);
          const time = context.currentTime;
          let source: AudioBufferSourceNode | undefined;
          if (length > 0) {
            source = context.createBufferSource();
            source.buffer = buffer;
            const volume = context.createGain();
            volume.gain.value = region.gain ?? 1;
            source.connect(volume).connect(context.destination);
            source.onended = () => { source?.disconnect(); volume.disconnect(); };
            source.start(time, offset, length);
          }
          playing = { fromMs: cursor, untilMs, time, source, region };
        } else {
          waiting = true;
          if (loadingPath !== path) {
            loadingPath = path;
            void callbacks.readAudio(path).then((buffer) => {
              if (!stopped && loadingPath === path) loaded = { path, buffer };
            }).catch((error) => {
              if (loadingPath === path && callbacks.regions().some((item) => item.audio?.path === path
                && item.startMs <= cursor && item.endMs > cursor)) fail(error);
            });
          }
        }
      } else {
        const quietUntil = region ? region.firstVoiceMs : next?.startMs ?? duration;
        if (quietUntil > cursor) {
          playing = { fromMs: cursor, untilMs: Math.min(duration, quietUntil), time: context.currentTime };
        } else {
          waiting = !!region;
        }
      }
    }
    callbacks.position(cursor, waiting);
    frame = requestAnimationFrame(tick);
  };
  frame = requestAnimationFrame(tick);
  return stop;
}
