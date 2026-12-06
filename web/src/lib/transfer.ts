import { parseRun } from './runs';
import { parseSettings } from './settings';
import { parseStats } from './stats';

const FORMAT = 1;
const MAX_BYTES = 1_000_000;

const strings = (raw: unknown) => Array.isArray(raw) && raw.every((x) => typeof x === 'string');

const RULES: [RegExp, (raw: unknown) => boolean][] = [
  [/^mahiear\.settings\.v2$/, (r) => parseSettings(r) !== null],
  [/^mahiear\.stats\.v1$/, (r) => parseStats(r) !== null],
  [/^mahiear\.run\.[a-z]+\.v1$/, (r) => parseRun(r) !== null],
  [/^mahiear\.lastOrder\.[a-z]+\.v1$/, strings],
  [/^mahiear\.selection\.v1$/, strings],
  [/^mahiear\.playlist\.v1$/, (r) => !!r && typeof r === 'object' && !Array.isArray(r)],
  [/^mahiear\.dataNotice\.v1$/, () => true],
];

function allowed(key: string, value: unknown): boolean {
  const rule = RULES.find(([re]) => re.test(key));
  return !!rule && rule[1](value);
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
  if (r.format !== FORMAT) return { ok: false, reason: 'Файл создан другой версией сайта и не поддерживается.' };
  const data: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(r.data as Record<string, unknown>)) if (allowed(k, v)) data[k] = v;
  if (Object.keys(data).length === 0) return { ok: false, reason: 'В файле нет данных прогресса.' };
  return { ok: true, data };
}

export function replaceAll(storage: Storage, data: Record<string, unknown>): void {
  const old: string[] = [];
  for (let i = 0; i < storage.length; i++) {
    const k = storage.key(i);
    if (k && RULES.some(([re]) => re.test(k))) old.push(k);
  }
  for (const k of old) storage.removeItem(k);
  for (const [k, v] of Object.entries(data)) storage.setItem(k, JSON.stringify(v));
}
