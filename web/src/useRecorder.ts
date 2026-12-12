import { useCallback, useEffect, useRef, useState } from 'react';
import { t as tx } from './i18n';

type Phase = 'idle' | 'starting' | 'recording';

export type Recorder = {
  supported: boolean;
  phase: Phase;
  seconds: number;
  error: string | null;
  /// The last take was too quiet to be speech. The daemon was never asked: a real ASR answers a
  /// silent clip with its most likely token, which for whisper models trained on Chinese is a
  /// filler character, and the duck then acts on a sentence nobody said.
  quiet: boolean;
  begin: () => Promise<void>;
  finish: () => Promise<Blob | null>;
};

const CANDIDATES = ['audio/webm;codecs=opus', 'audio/webm', 'audio/mp4', 'audio/ogg'];

/// Loudest root-mean-square seen during a take. Speech sits around 0.02–0.1 in float samples;
/// a quiet room is 0.0005–0.003. Anything under this never left a human's mouth.
const QUIET_RMS = 0.008;
/// A tap on the button is not a sentence, whatever its level.
const MIN_SECONDS = 0.35;

function pickMime(): string | undefined {
  if (typeof MediaRecorder === 'undefined') return undefined;
  return CANDIDATES.find((type) => MediaRecorder.isTypeSupported(type));
}

/** The browser's permission failures, in words an owner can act on. */
export function explain(error: unknown): string {
  if (error instanceof DOMException) {
    if (error.name === 'NotAllowedError')
      return tx('麦克风没被允许，浏览器地址栏里可以改', 'the microphone was not allowed; the browser address bar can change that');
    if (error.name === 'NotFoundError') return tx('没找到麦克风', 'no microphone found');
    if (error.name === 'NotReadableError') return tx('麦克风被别的程序占着', 'another program is holding the microphone');
  }
  return error instanceof Error ? error.message : String(error);
}

/**
 * Hold to talk. The recording goes to the daemon, which is where the ears are — the page only
 * captures and uploads, so what the duck hears is the same on a laptop and on a phone.
 *
 * The stream is closed after every take: a microphone that stays open lights up the menu bar and
 * makes an owner wonder what is listening.
 */
export function useRecorder(): Recorder {
  const [phase, setPhase] = useState<Phase>('idle');
  const [seconds, setSeconds] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const recorder = useRef<MediaRecorder | null>(null);
  const opening = useRef(false);
  const chunks = useRef<Blob[]>([]);
  const stream = useRef<MediaStream | null>(null);
  const ticker = useRef<number | null>(null);
  const [quiet, setQuiet] = useState(false);
  const meter = useRef<AnalyserNode | null>(null);
  const context = useRef<AudioContext | null>(null);
  const loudest = useRef(0);
  const this_seconds = useRef(0);
  const supported =
    typeof navigator !== 'undefined' &&
    !!navigator.mediaDevices?.getUserMedia &&
    typeof MediaRecorder !== 'undefined';

  const release = useCallback(() => {
    if (ticker.current !== null) {
      window.clearInterval(ticker.current);
      ticker.current = null;
    }
    stream.current?.getTracks().forEach((track) => track.stop());
    stream.current = null;
    meter.current = null;
    // Closing the context matters: Chrome keeps a running context alive, and an audio graph that
    // outlives its microphone is a leak that looks like a bug in the microphone.
    void context.current?.close().catch(() => {});
    context.current = null;
  }, []);

  const begin = useCallback(async () => {
    if (recorder.current || opening.current) return;
    if (!supported) {
      setError(tx('这个浏览器不能录音', 'this browser cannot record'));
      return;
    }
    setError(null);
    opening.current = true;
    setPhase('starting');
    try {
      const media = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: true, noiseSuppression: true },
      });
      const mime = pickMime();
      const instance = new MediaRecorder(media, mime ? { mimeType: mime } : undefined);
      chunks.current = [];
      instance.ondataavailable = (event) => {
        if (event.data.size > 0) chunks.current.push(event.data);
      };
      instance.start(120);
      recorder.current = instance;
      stream.current = media;
      setQuiet(false);
      loudest.current = 0;
      const graph = new AudioContext();
      const analyser = graph.createAnalyser();
      analyser.fftSize = 512;
      graph.createMediaStreamSource(media).connect(analyser);
      context.current = graph;
      meter.current = analyser;
      const samples = new Float32Array(analyser.fftSize);
      setSeconds(0);
      const startedAt = Date.now();
      ticker.current = window.setInterval(() => {
        const now = (Date.now() - startedAt) / 1000;
        this_seconds.current = now;
        setSeconds(now);
        const node = meter.current;
        if (!node) return;
        node.getFloatTimeDomainData(samples);
        let sum = 0;
        for (let i = 0; i < samples.length; i += 1) sum += samples[i] * samples[i];
        const rms = Math.sqrt(sum / samples.length);
        if (rms > loudest.current) loudest.current = rms;
      }, 100);
      setPhase('recording');
    } catch (caught) {
      release();
      setPhase('idle');
      setError(explain(caught));
    } finally {
      opening.current = false;
    }
  }, [release, supported]);

  const finish = useCallback(async (): Promise<Blob | null> => {
    const instance = recorder.current;
    if (!instance) {
      setPhase('idle');
      return null;
    }
    const audio = await new Promise<Blob>((resolve) => {
      const collect = () => resolve(new Blob(chunks.current, { type: instance.mimeType || 'audio/webm' }));
      instance.onstop = collect;
      if (instance.state === 'inactive') collect();
      else instance.stop();
    });
    const taken = this_seconds.current;
    recorder.current = null;
    chunks.current = [];
    release();
    setPhase('idle');
    setSeconds(0);
    const heard = loudest.current >= QUIET_RMS && taken >= MIN_SECONDS && audio.size > 0;
    setQuiet(!heard);
    return heard ? audio : null;
  }, [release]);

  useEffect(
    () => () => {
      recorder.current?.stop();
      recorder.current = null;
      release();
    },
    [release],
  );

  return { supported, phase, seconds, error, quiet, begin, finish };
}
