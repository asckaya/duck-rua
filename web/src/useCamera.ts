import { useEffect, useState } from 'react';
import { t as tx } from './i18n';

type Frame = {
  url: string | null;
  stream: string | null;
  note: string | null;
};

export type Camera = Frame & { dropStream: () => void };

const empty: Frame = { url: null, stream: null, note: null };

export function useCamera(path: string, interval: number, enabled = true): Camera {
  const [frame, setFrame] = useState(empty);
  const [fallback, setFallback] = useState(false);

  useEffect(() => {
    if (!enabled) return;
    const controller = new AbortController();
    const { signal } = controller;
    let timer = 0;
    let live: string | null = null;

    const tick = async () => {
      if (document.hidden) {
        timer = window.setTimeout(tick, interval);
        return;
      }
      let delay = interval;
      try {
        const response = await fetch(`${path}?t=${Date.now()}`, { cache: 'no-store', signal });
        if (!response.ok) {
          if (response.status === 404) delay *= 4;
          const note = (await response.text()).trim() || `HTTP ${response.status}`;
          if (!signal.aborted) setFrame({ ...empty, note });
        } else {
          const blob = await response.blob();
          if (signal.aborted) return;
          if (live) URL.revokeObjectURL(live);
          live = URL.createObjectURL(blob);
          const stream = fallback ? null : `${path}.mjpg?t=${Date.now()}`;
          setFrame({ url: live, stream, note: null });
          // An image error switches this effect to stills, even after hours of streaming.
          if (stream) return;
        }
      } catch {
        if (!signal.aborted) setFrame({ ...empty, note: tx('画面连接中断', 'Camera disconnected') });
      }
      if (!signal.aborted) timer = window.setTimeout(tick, delay);
    };

    void tick();
    return () => {
      controller.abort();
      window.clearTimeout(timer);
      if (live) URL.revokeObjectURL(live);
    };
  }, [path, interval, enabled, fallback]);

  return {
    ...(enabled ? frame : empty),
    dropStream: () => {
      setFrame(empty);
      setFallback(true);
    },
  };
}
