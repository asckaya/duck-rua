import { useCallback, useEffect, useRef, useState } from 'react';
import { teleop, type Twist } from './api';

export type Dir = 'fwd' | 'back' | 'left' | 'right' | 'ccw' | 'cw';

const ZERO: Twist = { vx: 0, vy: 0, vyaw: 0 };

const TWIST: Record<Dir, Twist> = {
  fwd: { vx: 1, vy: 0, vyaw: 0 },
  back: { vx: -1, vy: 0, vyaw: 0 },
  left: { vx: 0, vy: 1, vyaw: 0 },
  right: { vx: 0, vy: -1, vyaw: 0 },
  ccw: { vx: 0, vy: 0, vyaw: 1 },
  cw: { vx: 0, vy: 0, vyaw: -1 },
};

const KEY: Record<string, Dir> = {
  w: 'fwd',
  s: 'back',
  a: 'left',
  d: 'right',
  q: 'ccw',
  e: 'cw',
  arrowup: 'fwd',
  arrowdown: 'back',
  arrowleft: 'left',
  arrowright: 'right',
};

function twistOf(dirs: Iterable<Dir>): Twist {
  let vx = 0;
  let vy = 0;
  let vyaw = 0;
  for (const dir of dirs) {
    vx += TWIST[dir].vx;
    vy += TWIST[dir].vy;
    vyaw += TWIST[dir].vyaw;
  }
  return { vx, vy, vyaw };
}

function typing(event: KeyboardEvent): boolean {
  const target = event.target as HTMLElement | null;
  if (!target) return false;
  const tag = target.tagName.toLowerCase();
  return tag === 'input' || tag === 'textarea' || tag === 'select' || target.isContentEditable;
}

/**
 * Keyboard and on-screen pad, one state.
 *
 * 8 Hz because the daemon's deadman is 500 ms: four chances to keep a walk alive between every
 * dropped tick, and still cheap enough to run beside two camera polls. Releasing the last key
 * sends a zero twist rather than the `stop` tool — letting go of `W` should end a nudge, not
 * cancel a walk the model started.
 */
export function useTeleop(enabled: boolean, keyboard: boolean) {
  const tokens = useRef(new Map<Dir, Set<string>>());
  const [held, setHeld] = useState<Dir[]>([]);
  const heldNow = useRef<Dir[]>([]);

  const sync = useCallback(() => {
    const list: Dir[] = [];
    for (const [dir, holders] of tokens.current) if (holders.size > 0) list.push(dir);
    heldNow.current = list;
    setHeld(list);
  }, []);

  const press = useCallback(
    (dir: Dir, token: string) => {
      const holders = tokens.current.get(dir) ?? new Set<string>();
      holders.add(token);
      tokens.current.set(dir, holders);
      sync();
    },
    [sync],
  );

  const release = useCallback(
    (token: string) => {
      if (![...tokens.current.values()].some((holders) => holders.delete(token))) return;
      sync();
      if (heldNow.current.length === 0) void teleop(ZERO).catch(() => undefined);
    },
    [sync],
  );

  const releaseAll = useCallback(() => {
    if (!heldNow.current.length) return;
    tokens.current.clear();
    sync();
    void teleop(ZERO).catch(() => undefined);
  }, [sync]);

  useEffect(() => {
    if (!enabled) {
      releaseAll();
      return;
    }
    let busy = false;
    const timer = window.setInterval(async () => {
      if (busy || document.hidden || heldNow.current.length === 0) return;
      busy = true;
      try {
        await teleop(twistOf(heldNow.current));
      } catch {
        // The next tick retries; a dropped velocity is already covered by the deadman.
      }
      busy = false;
    }, 125);
    return () => window.clearInterval(timer);
  }, [enabled, releaseAll]);

  useEffect(() => {
    if (!enabled) return;
    const down = (event: KeyboardEvent) => {
      if (
        !keyboard ||
        event.repeat ||
        event.defaultPrevented ||
        event.metaKey ||
        event.ctrlKey ||
        event.altKey ||
        typing(event)
      )
        return;
      const dir = KEY[event.key.toLowerCase()];
      if (!dir) return;
      event.preventDefault();
      press(dir, `key:${event.key.toLowerCase()}`);
    };
    const up = (event: KeyboardEvent) => {
      if (!keyboard || !KEY[event.key.toLowerCase()]) return;
      release(`key:${event.key.toLowerCase()}`);
    };
    const blur = () => releaseAll();

    window.addEventListener('keydown', down);
    window.addEventListener('keyup', up);
    window.addEventListener('blur', blur);
    return () => {
      if (heldNow.current.length) releaseAll();
      window.removeEventListener('keydown', down);
      window.removeEventListener('keyup', up);
      window.removeEventListener('blur', blur);
    };
  }, [enabled, keyboard, press, release, releaseAll]);

  return { held, press, release, releaseAll };
}
