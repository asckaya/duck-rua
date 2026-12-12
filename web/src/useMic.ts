import { useCallback, useEffect, useRef, useState } from 'react';
import { micSocket } from './api';
import { explain } from './useRecorder';
import { t as tx } from './i18n';

export type MicState = 'idle' | 'asking' | 'listening' | 'error';

export type Mic = {
  supported: boolean;
  state: MicState;
  error: string | null;
  start: () => Promise<void>;
  stop: () => void;
  /** Silence the upload without closing the microphone (the duck is talking, or the owner is). */
  setMuted: (muted: boolean) => void;
};

/// The daemon's ears run at 16 kHz. Anything above it is resampled away before it is uploaded.
const RATE = 16_000;
/// 100 ms. Short enough that the tail of a sentence is not still in the pipe when the duck starts
/// talking, long enough that the socket carries 10 messages a second instead of hundreds.
const CHUNK = 1_600;
/// Blocks that may wait for the socket to open: a second of audio. Longer means the words are
/// older than the duck's answer, so the oldest block is dropped rather than queued.
const BACKLOG = 10;

/// This tab's name on the daemon's microphone lease: the socket carries it, so a reconnect inside
/// the two-second lease window renews rather than being refused as a second producer. Made once per
/// page load, and lazily, because `crypto.randomUUID` is absent outside a secure context — where a
/// module-level call would take the whole panel down before the microphone is ever asked for.
let tabId: string | null = null;
function sessionId(): string {
  if (!tabId) {
    const secure = globalThis.crypto;
    tabId =
      typeof secure?.randomUUID === 'function'
        ? secure.randomUUID()
        : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
  }
  return tabId;
}

/**
 * The microphone tap, as a worklet module source string.
 *
 * It lives in a `Blob`/`URL.createObjectURL` so the page keeps its single-file build: a worklet
 * added as a separate asset would be a second file for the daemon to serve and an `import.meta.url`
 * that Vite would rewrite.
 *
 * Resampling is linear with a fractional read head carried between blocks, so 44.1 kHz and
 * 48 kHz both come out as exactly 16000 samples per second with no drift. `process` is only
 * called while the node reaches the destination; the page wires it through a zero gain so the
 * microphone is pulled without being heard.
 */
const WORKLET = `
class MicTap extends AudioWorkletProcessor {
  constructor() {
    super();
    this.chunk = new Int16Array(${CHUNK});
    this.fill = 0;
    this.pos = 0;
    this.last = 0;
  }

  emit(sample) {
    const value = sample < -1 ? -1 : sample > 1 ? 1 : sample;
    this.chunk[this.fill] = Math.round(value * 32767);
    this.fill += 1;
    if (this.fill < this.chunk.length) return;
    this.port.postMessage(this.chunk.buffer, [this.chunk.buffer]);
    this.chunk = new Int16Array(${CHUNK});
    this.fill = 0;
  }

  process(inputs) {
    const input = inputs[0] && inputs[0][0];
    if (!input || !input.length) return true;
    // The previous block's last sample is this block's left neighbour, so a read position that
    // falls between two blocks still interpolates instead of clamping — otherwise the 2.7 ms block
    // boundary is a click in every hundred milliseconds uploaded.
    const data = new Float32Array(input.length + 1);
    data[0] = this.last;
    data.set(input, 1);
    this.last = input[input.length - 1];
    const step = sampleRate / ${RATE};
    let pos = this.pos + 1;
    while (pos < data.length) {
      const index = Math.floor(pos);
      const frac = pos - index;
      // At the end of the window there is no right neighbour yet; a fractional read there would
      // want the next block's first sample, so hold the last one instead.
      const left = data[index];
      const right = index + 1 < data.length ? data[index + 1] : left;
      this.emit(left * (1 - frac) + right * frac);
      pos += step;
    }
    // Carry the read head into the next block. Index 1 of the window is this block's first sample
    // and the next block's first sample sits one past the window's end.
    this.pos = pos - data.length;
    return true;
  }
}
registerProcessor('mic-tap', MicTap);
`;

function audioWorklet(): boolean {
  if (typeof navigator === 'undefined') return false;
  if (!navigator.mediaDevices?.getUserMedia) return false;
  if (typeof AudioContext === 'undefined' || typeof AudioWorkletNode === 'undefined') return false;
  return 'audioWorklet' in AudioContext.prototype;
}

/**
 * The page's ears.
 *
 * Hold-to-talk records one sentence and uploads it when it ends (`useRecorder`) — good for a
 * laptop where the microphone lighting up is a cost. The simulator needs the opposite: the duck
 * lives in a room, and its ears are a room away, so the page pushes 100 ms of the room at a time
 * for as long as the session lasts.
 *
 * The transport is a socket, not one request per block: the panel's pictures and relay already use
 * the handful of connections a browser allows per host, and a block that waits for a slot arrives
 * after the room has moved on. A socket is one connection for the whole session, so what the ears
 * get is the room without holes.
 *
 * Half duplex is not a preference: the speaker and the microphone are in the same room, so while
 * `/api/play` is sounding the upload stops and the block in hand is thrown away. The daemon cannot
 * echo-cancel what it never received.
 */
export function useMic(blocked: boolean): Mic {
  const [supported] = useState(audioWorklet);
  const [state, setState] = useState<MicState>('idle');
  const [error, setError] = useState<string | null>(null);

  const mute = useRef(false);
  // The duck's own stream, read at the moment a block lands rather than at render time: a sentence
  // that starts mid-block must cut the upload there, not on the next React pass.
  const sounding = useRef(blocked);
  sounding.current = blocked;

  const graph = useRef<AudioContext | null>(null);
  const tap = useRef<AudioWorkletNode | null>(null);
  const media = useRef<MediaStream | null>(null);
  const socket = useRef<WebSocket | null>(null);
  const waiting = useRef<Uint8Array<ArrayBuffer>[]>([]);
  const opening = useRef(false);
  // Bumped by every `release()`. `start()` awaits the permission prompt, the worklet module and
  // the socket, and the owner can switch the ears off in between: a session whose token no longer
  // matches is one nobody is waiting for, and it must not leave a graph behind.
  const session = useRef(0);

  const release = useCallback(() => {
    session.current += 1;
    const live = socket.current;
    socket.current = null;
    if (live) {
      // `null` reason: the daemon is not told why, only that this tab is done with the room.
      live.onmessage = null;
      live.onclose = null;
      live.onerror = null;
      if (live.readyState === WebSocket.CONNECTING || live.readyState === WebSocket.OPEN) {
        live.close();
      }
    }
    waiting.current.length = 0;
    tap.current?.disconnect();
    tap.current = null;
    media.current?.getTracks().forEach((track) => track.stop());
    media.current = null;
    // Chrome keeps a running context alive, and an audio graph that outlives its microphone is a
    // leak that looks like a bug in the microphone.
    void graph.current?.close().catch(() => {});
    graph.current = null;
  }, []);

  const stop = useCallback(() => {
    release();
    setState('idle');
    setError(null);
  }, [release]);

  /** One block into the socket, or held until it opens. */
  const carry = useCallback((block: Uint8Array<ArrayBuffer>) => {
    if (mute.current || sounding.current) {
      waiting.current.length = 0;
      return;
    }
    const live = socket.current;
    if (!live) return;
    if (live.readyState === WebSocket.OPEN) {
      live.send(block);
      return;
    }
    waiting.current.push(block);
    if (waiting.current.length > BACKLOG) {
      waiting.current.splice(0, waiting.current.length - BACKLOG);
    }
  }, []);

  const start = useCallback(async () => {
    if (opening.current || tap.current) return;
    if (!supported) {
      setError(tx('这个浏览器不能一直听（要 AudioWorklet）', 'this browser cannot listen continuously (AudioWorklet required)'));
      setState('error');
      return;
    }
    opening.current = true;
    const token = ++session.current;
    setError(null);
    setState('asking');
    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true },
      });
      if (session.current !== token) {
        stream.getTracks().forEach((track) => track.stop());
        return;
      }
      media.current = stream;

      const context = new AudioContext();
      graph.current = context;
      const url = URL.createObjectURL(new Blob([WORKLET], { type: 'text/javascript' }));
      try {
        await context.audioWorklet.addModule(url);
      } finally {
        URL.revokeObjectURL(url);
      }
      if (session.current !== token) {
        graph.current = null;
        void context.close();
        stream.getTracks().forEach((track) => track.stop());
        return;
      }
      if (context.state === 'suspended') void context.resume();

      const live = new WebSocket(micSocket(sessionId()));
      live.binaryType = 'arraybuffer';
      socket.current = live;
      live.onopen = () => {
        for (const block of waiting.current.splice(0)) live.send(block);
      };
      live.onmessage = (event: MessageEvent<unknown>) => {
        // The one refusal a socket can carry: another tab holds the lease, or the ears are not at
        // this rate. Either way the microphone is not ours to keep.
        const said = typeof event.data === 'string' ? event.data : '';
        release();
        setState('error');
        setError(said || tx('麦克风被拒绝', 'the microphone was refused'));
      };
      live.onclose = () => {
        if (socket.current !== live) return;
        socket.current = null;
        release();
        setState('error');
        setError(tx('和面板的连接断了', 'the connection to the panel dropped'));
      };

      const node = new AudioWorkletNode(context, 'mic-tap');
      tap.current = node;
      node.port.onmessage = (event: MessageEvent<ArrayBuffer>) => {
        carry(new Uint8Array(event.data));
      };

      // A worklet is only pulled while it reaches the destination, and a zero gain means nothing
      // of the microphone comes back out of the speakers.
      const silence = context.createGain();
      silence.gain.value = 0;
      context.createMediaStreamSource(stream).connect(node);
      node.connect(silence).connect(context.destination);

      setState('listening');
    } catch (caught) {
      release();
      setState('error');
      setError(explain(caught));
    } finally {
      opening.current = false;
    }
  }, [carry, release, supported]);

  const setMuted = useCallback((muted: boolean) => {
    mute.current = muted;
    // Muted means the microphone is not the ear right now: what is waiting is already stale.
    if (muted) waiting.current.length = 0;
  }, []);

  useEffect(() => () => release(), [release]);

  return { supported, state, error, start, stop, setMuted };
}
