import { useEffect, useRef, useState } from 'react';
import { t as tx } from './i18n';

export type Camera = {
  /** One still, for the first paint and for the `<img>` fallback. */
  url: string | null;
  /**
   * A `multipart/x-mixed-replace` address, once the endpoint has answered.
   *
   * The head camera costs about 90 ms of snapshot work per frame inside `mediad`, so polling
   * can never look like video: the browser decodes each still from scratch and blanks the pane
   * while it waits. A long-lived multipart body is decoded in place — same frames, no blanking.
   */
  stream: string | null;
  /** False once the endpoint has said 404 — the pane cares, the page does not crash. */
  present: boolean;
  note: string | null;
  /** Give up on the stream (it errored) and go back to one still at a time. */
  dropStream: () => void;
};

async function readError(response: Response): Promise<string> {
  try {
    const body = (await response.json()) as { error?: string };
    return body.error ?? `HTTP ${response.status}`;
  } catch {
    return (await response.text().catch(() => '')) || `HTTP ${response.status}`;
  }
}

/**
 * One JPEG at a time, swapped only when the next one is fully in hand.
 *
 * The old panel pointed an `<img>` at the endpoint and hoped; that leaves a blank rectangle
 * whenever a frame is late. Preloading into an object URL means the pane never blinks, and
 * fetching (rather than an image tag) is also the only way to see the 404 that says
 * "there is no simulator view on this robot".
 */
export function useCamera(path: string, interval: number, enabled = true): Camera {
  const [url, setUrl] = useState<string | null>(null);
  const [stream, setStream] = useState<string | null>(null);
  const [present, setPresent] = useState(true);
  const [note, setNote] = useState<string | null>(null);
  const live = useRef<string | null>(null);
  const streamRef = useRef<string | null>(null);

  streamRef.current = stream;

  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    let timer = 0;
    let busy = false;

    const swap = (next: string | null) => {
      if (live.current) URL.revokeObjectURL(live.current);
      live.current = next;
      if (alive) setUrl(next);
    };

    const tick = async () => {
      if (!alive) return;
      if (document.hidden) {
        timer = window.setTimeout(tick, interval);
        return;
      }
      if (!busy) {
        busy = true;
        try {
          const response = await fetch(`${path}?t=${Date.now()}`, { cache: 'no-store' });
          if (response.ok) {
            const blob = await response.blob();
            if (alive) {
              swap(URL.createObjectURL(blob));
              setPresent(true);
              setNote(null);
              // One still is enough to know the picture is there; from here the browser keeps
              // the same <img> and the stream replaces it in place.
              setStream(`${path}.mjpg?t=${Date.now()}`);
            }
          } else if (response.status === 404) {
            if (alive) {
              setPresent(false);
              setNote(await readError(response));
            }
            busy = false;
            timer = window.setTimeout(tick, interval * 4);
            return;
          } else if (alive) {
            setNote(tx('取画面失败 {status}', 'could not fetch the picture: {status}', { status: response.status }));
          }
        } catch {
          if (alive) setNote(tx('画面连接中断', 'the picture stream dropped'));
        }
        busy = false;
      }
      // Once streaming, polling stops: the browser owns the refresh, and a second source would
      // only compete with it for the same 90 ms of snapshot work.
      if (alive && !streamRef.current) timer = window.setTimeout(tick, interval);
    };

    tick();
    return () => {
      alive = false;
      window.clearTimeout(timer);
      if (live.current) {
        URL.revokeObjectURL(live.current);
        live.current = null;
      }
    };
  }, [path, interval, enabled]);

  return { url, stream, present, note, dropStream: () => setStream(null) };
}
