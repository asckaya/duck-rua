import { useCallback, useRef } from 'react';
import { speakStream } from './api';

/**
 * The duck's voice, played as it is made.
 *
 * The daemon streams bare `s16le` while the speech server is still synthesising, so the first
 * syllable is audible about a tenth of a second after the reply frame instead of after the whole
 * sentence. Web Audio is what makes that possible without a container: each chunk becomes an
 * `AudioBuffer` queued at the end of the previous one, in order, on one clock.
 *
 * The alternative — `MediaSource` — needs a muxed container, which a speech server that streams
 * `pcm` does not give us, and which cannot start until it has a header.
 *
 * Two streams feed that clock: `/api/speak` (one sentence the page asked for) and `/api/play`
 * (whatever the duck's own ears answered, pushed by the daemon). They arrive in the same shape,
 * so they share one queue — a second queue would let two sentences talk over each other, and the
 * microphone's half-duplex gate would have to ask both whether the duck is talking.
 */
export type Speaker = {
  /** Say something, cutting off whatever is playing. */
  say: (text: string) => void;
  /** Stop mid-sentence. */
  hush: () => void;
};

type Listener = (sounding: boolean) => void;

export type Queue = {
  /**
   * A new utterance begins: drop what is still queued and put the cursor 40 ms out, at the
   * announced format. 40 ms is what `source.start` needs after `currentTime` to be heard as
   * "now" rather than as a clipped first syllable.
   */
  open: (rate: number, channels: number) => void;
  /** One chunk of interleaved samples, at the format `open` announced. */
  push: (pcm: Int16Array) => void;
  /** Everything stops, now. */
  hush: () => void;
  /** Called with `true` when the queue starts making sound and `false` when it runs dry. */
  watch: (listener: Listener) => () => void;
};

function createQueue(): Queue {
  let context: AudioContext | null = null;
  let nodes: AudioBufferSourceNode[] = [];
  let at = 0;
  let rate = 24_000;
  let channels = 1;
  let current = false;
  const listeners = new Set<Listener>();

  const report = () => {
    const next = nodes.length > 0;
    if (next === current) return;
    current = next;
    for (const listener of listeners) listener(current);
  };

  const wake = () => {
    window.removeEventListener('pointerdown', wake);
    window.removeEventListener('keydown', wake);
    void context?.resume();
  };

  const graph = () => {
    if (!context) {
      context = new AudioContext();
      // A page that has not been clicked yet has a suspended context, and resuming only when a
      // chunk is already queued loses the head of the first word. Any gesture will do: the first
      // one is the permission to make a sound.
      if (context.state === 'suspended') {
        window.addEventListener('pointerdown', wake);
        window.addEventListener('keydown', wake);
      }
    }
    // Safari suspends the context again after the tab has been asleep.
    if (context.state === 'suspended') void context.resume();
    return context;
  };

  const hush = () => {
    for (const node of nodes) {
      try {
        node.stop();
      } catch {
        // Already finished: `stop` on a node that ended is a no-op that throws.
      }
    }
    nodes = [];
    report();
  };

  const open = (hz: number, count: number) => {
    hush();
    rate = hz;
    channels = count;
    at = graph().currentTime + 0.04;
  };

  const push = (pcm: Int16Array) => {
    const ac = graph();
    const frames = Math.floor(pcm.length / channels);
    if (!frames) return;
    // The only place `s16le` becomes float: one conversion, so a chunk that came from the mouth
    // and a chunk that came from the ears cannot end up at different levels.
    const buffer = ac.createBuffer(channels, frames, rate);
    for (let channel = 0; channel < channels; channel += 1) {
      const samples = buffer.getChannelData(channel);
      for (let frame = 0; frame < frames; frame += 1) {
        samples[frame] = pcm[frame * channels + channel] / 32768;
      }
    }
    const source = ac.createBufferSource();
    source.buffer = buffer;
    source.connect(ac.destination);
    // If the clause arrived after the last one finished — the server is slower than it is
    // speaking — the cursor is in the past, and the buffer starts now. The cursor then moves to
    // *this* start, not to where the previous clause would have ended, or the next clause is
    // scheduled over the top of this one.
    const start = Math.max(at, ac.currentTime);
    source.start(start);
    at = start + buffer.duration;
    nodes.push(source);
    report();
    source.onended = () => {
      nodes = nodes.filter((node) => node !== source);
      report();
    };
  };

  const watch = (listener: Listener) => {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  };

  return { open, push, hush, watch };
}

/**
 * One audio graph for the page, created on the first chunk and kept for the tab's lifetime. A
 * fresh `AudioContext` per sentence costs a click of latency at every turn and a suspended
 * context that has to be resumed again.
 */
let shared: Queue | null = null;

/**
 * The page's one output queue, shared by `useSpeaker` here and `usePlayStream` in `useSpeaker.ts`.
 * Two queues would let a sentence from `/api/speak` and a sentence from `/api/play` talk over each
 * other, and the microphone's half-duplex gate would have to ask both whether the duck is talking.
 */
export const queue = () => (shared ??= createQueue());

export function useSpeaker(): Speaker {
  const abort = useRef<AbortController | null>(null);

  const hush = useCallback(() => {
    abort.current?.abort();
    abort.current = null;
    queue().hush();
  }, []);

  const say = useCallback(
    (text: string) => {
      hush();
      const control = new AbortController();
      abort.current = control;

      void speakStream(
        text,
        (rate, channels) => queue().open(rate, channels),
        (pcm) => queue().push(pcm),
        control.signal,
      ).catch(() => {
        // A mouth that failed is a footnote: the words are already on screen.
      });
    },
    [hush],
  );

  return { say, hush };
}
