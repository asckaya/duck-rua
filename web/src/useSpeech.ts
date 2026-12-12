import { useCallback, useEffect, useRef, useState } from 'react';
import { t as tx } from './i18n';

/* The Web Speech API is not in TypeScript's DOM lib everywhere, and it is prefixed in Safari. */
type RecognitionResult = { transcript: string };
type RecognitionResults = ArrayLike<{ isFinal: boolean; 0: RecognitionResult }>;
type RecognitionEvent = { resultIndex: number; results: RecognitionResults };
type Recognition = {
  lang: string;
  interimResults: boolean;
  continuous: boolean;
  onresult: ((event: RecognitionEvent) => void) | null;
  onerror: ((event: { error: string }) => void) | null;
  onend: (() => void) | null;
  start: () => void;
  stop: () => void;
  abort: () => void;
};
type RecognitionCtor = new () => Recognition;

function recognitionCtor(): RecognitionCtor | null {
  const scope = window as unknown as {
    SpeechRecognition?: RecognitionCtor;
    webkitSpeechRecognition?: RecognitionCtor;
  };
  return scope.SpeechRecognition ?? scope.webkitSpeechRecognition ?? null;
}

/**
 * A sentence, said once. The browser is the ASR; nothing is uploaded by this page, and the
 * text lands in the same box the owner would have typed into.
 */
export function useDictation(onFinal: (text: string) => void) {
  const [supported] = useState(() => recognitionCtor() !== null);
  const [listening, setListening] = useState(false);
  const [interim, setInterim] = useState('');
  const [error, setError] = useState<string | null>(null);
  const rec = useRef<Recognition | null>(null);
  const heard = useRef('');
  const final = useRef(onFinal);
  final.current = onFinal;

  const stop = useCallback(() => {
    rec.current?.stop();
  }, []);

  const start = useCallback(() => {
    const Ctor = recognitionCtor();
    if (!Ctor) {
      setError(tx('这个浏览器没有语音识别（Chrome、Edge、Safari 有）', 'this browser has no speech recognition (Chrome, Edge and Safari do)'));
      return;
    }
    const recognition = new Ctor();
    recognition.lang = 'zh-CN';
    recognition.interimResults = true;
    recognition.continuous = false;
    heard.current = '';
    setError(null);
    setInterim('');

    recognition.onresult = (event) => {
      let text = '';
      for (let i = 0; i < event.results.length; i += 1) text += event.results[i][0].transcript;
      heard.current = text;
      setInterim(text);
    };
    recognition.onerror = (event) => {
      if (event.error === 'no-speech' || event.error === 'aborted') return;
      setError(tx('语音识别：{why}', 'speech recognition: {why}', { why: event.error }));
    };
    recognition.onend = () => {
      rec.current = null;
      setListening(false);
      setInterim('');
      const text = heard.current.trim();
      heard.current = '';
      if (text) final.current(text);
    };

    rec.current = recognition;
    setListening(true);
    try {
      recognition.start();
    } catch {
      rec.current = null;
      setListening(false);
      setError(tx('麦克风打不开，检查浏览器权限', 'the microphone would not open; check the browser permissions'));
    }
  }, []);

  const toggle = useCallback(() => {
    if (rec.current) stop();
    else start();
  }, [start, stop]);

  useEffect(
    () => () => {
      rec.current?.abort();
      rec.current = null;
    },
    [],
  );

  return { supported, listening, interim, error, start, stop, toggle, clearError: () => setError(null) };
}

const CJK = /[\u3400-\u9fff]/;

/** The duck's own voice, if the owner wants the laptop to talk. Optional by design. */
export function useSpeechOutput(on: boolean) {
  const supported = typeof window !== 'undefined' && 'speechSynthesis' in window;

  const cancel = useCallback(() => {
    if (supported) window.speechSynthesis.cancel();
  }, [supported]);

  const speak = useCallback(
    (text: string) => {
      if (!supported || !on) return;
      const clean = text.replace(/[*_`#>]/g, '').trim();
      if (!clean) return;
      window.speechSynthesis.cancel();
      const utterance = new SpeechSynthesisUtterance(clean.slice(0, 400));
      utterance.lang = CJK.test(clean) ? 'zh-CN' : 'en-US';
      utterance.rate = 1.02;
      window.speechSynthesis.speak(utterance);
    },
    [on, supported],
  );

  useEffect(
    () => () => {
      if (supported) window.speechSynthesis.cancel();
    },
    [supported],
  );

  return { supported, speak, cancel };
}
