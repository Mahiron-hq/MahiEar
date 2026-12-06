import { signal } from '@preact/signals';
import { engine } from './audio/engine';
import type { Catalog } from './lib/manifest';
import { quiz } from './lib/quizzes';
import { isQuizCode, isQuizRoute, LEGACY_QUIZ, parseRoute, pathFor, type Route } from './lib/routes';
import { DEFAULTS, migrateSettingsV1, parseSettings, sanitize, type Settings } from './lib/settings';
import { load, remove, save } from './lib/storage';

export type Screen = Route;

export const screen = signal<Screen>(parseRoute(location.pathname));
export const cat = signal<Catalog | null>(null);
export const catalogState = signal<'loading' | 'ready' | 'error' | 'missing'>('loading');
export const settings = signal<Settings>(DEFAULTS);

export interface Toast {
  id: number;
  text: string;
}
export const toasts = signal<Toast[]>([]);

export interface Notice {
  title: string;
  text: string;
}
export const notices = signal<Notice[]>([]);

let toastSeq = 0;

export function toast(text: string, ms = 3500): void {
  const id = ++toastSeq;
  toasts.value = [...toasts.value.filter((t) => t.text !== text), { id, text }].slice(-3);
  setTimeout(() => {
    toasts.value = toasts.value.filter((t) => t.id !== id);
  }, ms);
}

export function notice(title: string, text: string): void {
  if (notices.value.some((n) => n.title === title && n.text === text)) return;
  notices.value = [...notices.value, { title, text }];
}

export function dismissNotice(): void {
  notices.value = notices.value.slice(1);
}

const SCREEN_KEY = 'mahiear.screen.v1';

let fromHistory = false;

// hub: path of the previous history entry when it is a menu; up: the previous entry is the quiz chooser
type HistoryState = { hub?: string; up?: boolean } | null;

const isHub = (r: Screen) => r.name === 'chooser' || r.name === 'home';

let hub: Screen = { name: 'chooser' };

export function resolveRoute(next: Screen): Screen {
  const cur = screen.value;
  const own = isQuizRoute(cur) ? cur.quiz : undefined;
  if (next.name === 'home' && !next.quiz) return own ? { name: 'home', quiz: own } : hub;
  if (isQuizRoute(next) && !next.quiz) return { ...next, quiz: own ?? quiz.value ?? LEGACY_QUIZ };
  return next;
}

export function navigate(target: Screen, replace = false): void {
  const prev = screen.value;
  const next = resolveRoute(target);
  screen.value = next;
  if (isHub(next)) hub = next;
  if (next.name !== 'notfound') save(SCREEN_KEY, next);
  if (fromHistory) return;
  const path = pathFor(next);
  const st = history.state as HistoryState;
  try {
    if (isHub(next)) {
      if (!replace && st?.hub === path && !isHub(prev)) history.back();
      else if (!replace && next.name === 'chooser' && prev.name === 'home' && st?.up) history.back();
      else if (!replace && next.name === 'home' && prev.name === 'chooser' && location.pathname === '/')
        history.pushState({ up: true }, '', path);
      else history.replaceState({ up: st?.up ?? false }, '', path);
    } else if (!replace && isHub(prev) && location.pathname === pathFor(prev)) {
      history.pushState({ hub: location.pathname }, '', path);
    } else if (location.pathname !== path || replace) {
      history.replaceState({ hub: st?.hub }, '', path);
    }
  } catch {
    return;
  }
}

export function followHistory(apply: () => void): void {
  fromHistory = true;
  try {
    apply();
  } finally {
    fromHistory = false;
  }
}

export function savedScreen(): Screen | null {
  const l = load(SCREEN_KEY, (raw) => {
    if (!raw || typeof raw !== 'object') return null;
    const r = raw as Record<string, unknown>;
    const code = typeof r.quiz === 'string' && isQuizCode(r.quiz) ? r.quiz : LEGACY_QUIZ;
    if ((r.name === 'prep' || r.name === 'finish') && (r.kind === 'full' || r.kind === 'selective' || r.kind === 'random'))
      return { name: r.name, kind: r.kind, quiz: code } as Screen;
    return null;
  });
  return l.status === 'ok' ? l.value : null;
}

const SETTINGS_KEY = 'mahiear.settings.v2';
const SETTINGS_V1_KEY = 'mahiear.settings.v1';

export function initSettings(): 'ok' | 'reset' {
  const l = load(SETTINGS_KEY, parseSettings);
  let status: 'ok' | 'reset' = l.status === 'corrupt' ? 'reset' : 'ok';
  if (l.status === 'ok') settings.value = l.value;
  else if (l.status === 'missing') {
    const old = load(SETTINGS_V1_KEY, migrateSettingsV1);
    settings.value = old.status === 'ok' ? old.value : DEFAULTS;
    if (old.status === 'corrupt') status = 'reset';
    if (old.status === 'ok') save(SETTINGS_KEY, old.value);
    if (old.status !== 'missing') remove(SETTINGS_V1_KEY);
  } else settings.value = DEFAULTS;
  engine.setNormalize(settings.value.normalize);
  engine.setVolume(settings.value.volume);
  return status;
}

export function updateSettings(patch: Partial<Settings>): void {
  const next = sanitize({ ...settings.value, ...patch });
  settings.value = next;
  save(SETTINGS_KEY, next);
  engine.setNormalize(next.normalize);
  engine.setVolume(next.volume);
}

export function resetSettings(): void {
  updateSettings({ ...DEFAULTS, volume: settings.value.volume });
}
