import { legacyTarget, splitQuizKey } from './quizzes';
import { parseRun } from './runs';
import { parseSettings } from './settings';
import { parseStats } from './stats';

const FORMAT = 2;
const MAX_BYTES = 1_000_000;

const strings = (raw: unknown) => Array.isArray(raw) && raw.every((x) => typeof x === 'string');

const GLOBAL: Record<string, (raw: unknown) => boolean> = {
  'mahiear.settings.v2': (r) => parseSettings(r) !== null,
  'mahiear.playlist.v1': (r) => !!r && typeof r === 'object' && !Array.isArray(r),
  'mahiear.dataNotice.v1': () => true,
};

// per-quiz progress; the cached excerpt lists are not progress
const PER_QUIZ: Record<string, (raw: unknown) => boolean> = {
  'stats.v1': (r) => parseStats(r) !== null,
  'selection.v1': strings,
  'run.full.v1': (r) => parseRun(r)?.kind === 'full',
  'run.selective.v1': (r) => parseRun(r)?.kind === 'selective',
  'run.random.v1': (r) => parseRun(r)?.kind === 'random',
  'lastOrder.full.v1': strings,
  'lastOrder.selective.v1': strings,
  'lastOrder.random.v1': strings,
};

function rule(key: string): ((raw: unknown) => boolean) | undefined {
  if (Object.hasOwn(GLOBAL, key)) return GLOBAL[key];
  const q = splitQuizKey(key);
  return q && Object.hasOwn(PER_QUIZ, q.name) ? PER_QUIZ[q.name] : undefined;
}

function allowed(key: string, value: unknown): boolean {
  const check = rule(key);
  return !!check && check(value);
}

export interface Exported {
  app: 'MahiEar';
  format: number;
  exported: string;
  data: Record<string, unknown>;
}

export function collect(storage: Storage): Exported {
  const data: Record<string, unknown> = {};
  for (let i = 0; i < storage.length; i++) {
    const key = storage.key(i);
    if (!key) continue;
    const text = storage.getItem(key);
    if (text === null) continue;
    try {
      const value: unknown = JSON.parse(text);
      if (allowed(key, value)) data[key] = value;
    } catch {
      continue;
    }
  }
  return { app: 'MahiEar', format: FORMAT, exported: new Date().toISOString(), data };
}

export type ParsedImport = { ok: true; data: Record<string, unknown> } | { ok: false; reason: string };

export function parseImport(text: string): ParsedImport {
  if (text.length > MAX_BYTES) return { ok: false, reason: 'Файл слишком большой.' };
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    return { ok: false, reason: 'Это не файл прогресса MahiEar.' };
  }
  if (!raw || typeof raw !== 'object') return { ok: false, reason: 'Это не файл прогресса MahiEar.' };
  const r = raw as Record<string, unknown>;
  if (r.app !== 'MahiEar' || !r.data || typeof r.data !== 'object' || Array.isArray(r.data))
    return { ok: false, reason: 'Это не файл прогресса MahiEar.' };
  if (r.format !== FORMAT && r.format !== 1)
    return { ok: false, reason: 'Файл создан другой версией сайта и не поддерживается.' };
  const data: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(r.data as Record<string, unknown>)) {
    // files of the single-quiz site hold the progress of the old quiz
    const key = r.format === 1 ? (legacyTarget(k) ?? k) : k;
    if (allowed(key, v)) data[key] = v;
  }
  if (Object.keys(data).length === 0) return { ok: false, reason: 'В файле нет данных прогресса.' };
  return { ok: true, data };
}

export function replaceAll(storage: Storage, data: Record<string, unknown>): void {
  const old: string[] = [];
  for (let i = 0; i < storage.length; i++) {
    const k = storage.key(i);
    if (k && rule(k)) old.push(k);
  }
  for (const k of old) storage.removeItem(k);
  for (const [k, v] of Object.entries(data)) storage.setItem(k, JSON.stringify(v));
}
