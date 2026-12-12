import { useCallback, useEffect, useRef, useState } from 'react';

export function usePoll<T>(load: () => Promise<T>, every: number, enabled = true) {
  const [value, setValue] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [edition, setEdition] = useState(0);
  const latest = useRef(load);
  latest.current = load;

  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    let timer = 0;

    const tick = async () => {
      if (!alive) return;
      if (!document.hidden) {
        try {
          const next = await latest.current();
          if (alive) {
            setValue(next);
            setError(null);
          }
        } catch (caught) {
          if (alive) setError(caught instanceof Error ? caught.message : String(caught));
        }
      }
      if (alive) timer = window.setTimeout(tick, every);
    };

    tick();
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [every, enabled, edition]);

  /** Re-read now instead of waiting out the interval (after a tool call, a save, a stop). */
  const refresh = useCallback(() => setEdition((n) => n + 1), []);

  return { value, error, refresh };
}
