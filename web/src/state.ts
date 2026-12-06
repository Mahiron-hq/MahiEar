import { signal } from '@preact/signals';
import { engine } from './audio/engine';
import type { Catalog } from './lib/manifest';
import { parseRoute, pathFor, titleFor, type Route } from './lib/routes';
import { DEFAULTS, migrateSettingsV1, parseSettings, sanitize, type Settings } from './lib/settings';
import { load, remove, save } from './lib/storage';

export type Screen = Route;

export const screen = signal<Screen>(parseRoute(location.pathname));
export const cat = signal<Catalog | null>(null);
export const catalogState = signal<'loading' | 'ready' | 'error'>('loading');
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

type HistoryState = { home?: boolean } | null;

export function navigate(next: Screen, replace = false): void {
  const prev = screen.value;
  screen.value = next;
  if (next.name !== 'notfound') save(SCREEN_KEY, next);
  document.title = titleFor(next);
  if (fromHistory) return;
  const path = pathFor(next);
  const st = history.state as HistoryState;
  try {
    if (next.name === 'home') {
      if (!replace && st?.home && prev.name !== 'home') history.back();
      else history.replaceState({}, '', path);
    } else if (!replace && prev.name === 'home' && location.pathname === '/') {
      history.pushState({ home: true }, '', path);
    } else if (location.pathname !== path || replace) {
      history.replaceState({ home: st?.home ?? false }, '', path);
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
    if ((r.name === 'prep' || r.name === 'finish') && (r.kind === 'full' || r.kind === 'selective' || r.kind === 'random'))
      return { name: r.name, kind: r.kind } as Screen;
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
