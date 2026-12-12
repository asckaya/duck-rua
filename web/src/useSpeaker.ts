import { useEffect, useState } from 'react';
import { playStream } from './api';
import { queue } from './audio';

export type Play = {
  /** True while anything of the duck's own stream is coming out of this page's speakers. */
  sounding: boolean;
};

/**
 * `GET /api/play`, as sound.
 *
 * The daemon sends whatever the duck's own ears answered to this stream, so it is a session, not a
 * turn: it has no `done` frame, and the page reconnects by itself when it ends — a restarted daemon
 * or a network that blinked is not a reason for the duck to go mute in the browser.
 *
 * The samples go into the queue in `audio.ts`, the same one `useSpeaker` fills: `/api/speak` and
 * `/api/play` are the same shape of sound, and one scheduler is what keeps them from talking over
 * each other. That queue also owns the `AudioContext`, and it resumes it on the first gesture —
 * browsers refuse to start audio before the page has been touched, and the duck may speak before
 * the owner touches anything.
 */
export function usePlayStream(): Play {
  const [sounding, setSounding] = useState(false);

  useEffect(() => queue().watch(setSounding), []);

  useEffect(() => {
    const control = new AbortController();
    let stopped = false;
    let retry: number | null = null;

    // `pcm` is base64 of interleaved `s16le`. A stray odd byte is dropped: a sample is two bytes
    // and a chunk boundary does not know that.
    const decode = (b64: string) => {
      const binary = atob(b64);
      const bytes = new Uint8Array(binary.length);
      for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
      const even = bytes.length - (bytes.length % 2);
      return new Int16Array(bytes.buffer, 0, even / 2);
    };

    const connect = async () => {
      // The format is announced on every frame; `open` runs only for the first frame of a
      // connection (or when the format changes), because it moves the cursor and would cut a
      // sentence in half.
      let rate = 0;
      let channels = 0;
      try {
        await playStream((event) => {
          const pcm = decode(event.pcm);
          if (!pcm.length) return;
          if (event.rate !== rate || event.channels !== channels) {
            rate = event.rate;
            channels = event.channels;
            queue().open(rate, channels);
          }
          queue().push(pcm);
        }, control.signal);
      } catch {
        // The stream ended, or never opened. Retry below: the transcript is still on screen, and a
        // second of silence is not a reason to lose the rest of the session.
      }
      if (stopped) return;
      retry = window.setTimeout(() => void connect(), 1000);
    };

    void connect();

    return () => {
      stopped = true;
      if (retry !== null) window.clearTimeout(retry);
      control.abort();
      queue().hush();
    };
  }, []);

  return { sounding };
}
