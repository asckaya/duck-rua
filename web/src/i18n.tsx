/// Two languages, inline.
///
/// Every string the panel shows is written at the place it is shown, as a pair:
///
/// ```tsx
/// const t = useT();
/// return <span>{t('耳朵关着', 'Ears off')}</span>;
/// ```
///
/// A side-by-side dictionary was the other option, and it is the wrong shape here: with ~200
/// strings the dictionaries drift the moment one entry is missed, and a translator has to hold
/// the file open in one window and the code in another to find out what the string means in
/// context. Keeping the pair at the call site makes an untranslated string impossible (it would
/// not compile — there is no one-argument form) and makes the surrounding code its own comment.
///
/// What this does *not* do is pluralisation, gender or word order differences beyond `{name}`
/// substitution. English and Chinese share a word order closely enough for this panel; a third
/// language would want a real message catalogue.
import { useCallback, useSyncExternalStore } from 'react';

export const LOCALES = ['zh', 'en'] as const;
export type Locale = (typeof LOCALES)[number];

/// What the panel calls itself in each language, for the switch.
export const LOCALE_NAME: Record<Locale, string> = { zh: '中文', en: 'English' };

const STORE = 'agentd.locale';

function saved(): Locale | null {
  try {
    const value = localStorage.getItem(STORE);
    return value === 'zh' || value === 'en' ? value : null;
  } catch {
    // Storage can be denied (private windows, embedded views). A panel that cannot remember the
    // choice is still a usable panel; a panel that throws on boot is not.
    return null;
  }
}

function preferred(): Locale {
  const stored = saved();
  if (stored) return stored;
  // The browser's first language decides, not the daemon's: the panel is read by whoever is
  // holding the phone, and that is not the same person as the one who wrote `agentd.toml`.
  const language = typeof navigator === 'undefined' ? '' : navigator.language;
  return language.toLowerCase().startsWith('zh') ? 'zh' : 'en';
}

let current: Locale = preferred();
const listeners = new Set<() => void>();

export function locale(): Locale {
  return current;
}

export function setLocale(next: Locale): void {
  if (next === current) return;
  current = next;
  try {
    localStorage.setItem(STORE, next);
  } catch {
    // See `saved`. The choice still applies to this page.
  }
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/// The locale, as state: a component that reads it re-renders when the switch moves.
export function useLocale(): Locale {
  return useSyncExternalStore(subscribe, locale, locale);
}

type Vars = Record<string, string | number>;

function fill(text: string, vars?: Vars): string {
  if (!vars) return text;
  return text.replace(/\{(\w+)\}/g, (whole, name: string) => (name in vars ? String(vars[name]) : whole));
}

/// Translate outside a component — error messages built in a hook or a request helper.
///
/// Not reactive: text already in a variable keeps the language it was built in. That is the
/// right behaviour for an error message that describes something that already happened.
export function t(zh: string, en: string, vars?: Vars): string {
  return fill(current === 'en' ? en : zh, vars);
}

/// What `useT` returns, for the helpers that take a translator as an argument.
export type TFn = (zh: string, en: string, vars?: Vars) => string;

/// The same thing, subscribed to the switch.
///
/// Stable between renders and between switches: a callback that closes over it does not have to
/// be rebuilt every time the panel draws, only when the language actually changes.
export function useT(): TFn {
  const active = useLocale();
  return useCallback<TFn>((zh, en, vars) => fill(active === 'en' ? en : zh, vars), [active]);
}
