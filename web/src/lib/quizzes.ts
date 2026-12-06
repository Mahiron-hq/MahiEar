import { signal } from '@preact/signals';
import { parseManifest, type Manifest } from './manifest';
import { isQuizCode, LEGACY_QUIZ } from './routes';
import { load, save } from './storage';

export interface QuizMeta {
  code: string;
  title: string;
  finished: boolean;
  restricted: boolean;
}

export interface QuizSummary extends QuizMeta {
  tracks: number;
  works: number;
}

export const quiz = signal<string | null>(null);
export const quizMeta = signal<QuizMeta | null>(null);
export const quizList = signal<QuizSummary[] | null>(null);
export const quizListState = signal<'loading' | 'ready' | 'error'>('loading');

const LIST_KEY = 'mahiear.quizzes.v1';
const PREFIX = 'mahiear.q.';

// stored per quiz under mahiear.q.<code>.<name>
export const QUIZ_KEYS = [
  'stats.v1',
  'selection.v1',
  'manifest.v1',
  'run.full.v1',
  'run.selective.v1',
  'run.random.v1',
  'lastOrder.full.v1',
  'lastOrder.selective.v1',
  'lastOrder.random.v1',
] as const;

export function qkey(name: string, code: string | null = quiz.value): string {
  return `${PREFIX}${code ?? LEGACY_QUIZ}.${name}`;
}

export function splitQuizKey(key: string): { code: string; name: string } | null {
  if (!key.startsWith(PREFIX)) return null;
  const rest = key.slice(PREFIX.length);
  const dot = rest.indexOf('.');
  if (dot <= 0) return null;
  const code = rest.slice(0, dot);
  const name = rest.slice(dot + 1);
  return isQuizCode(code) && (QUIZ_KEYS as readonly string[]).includes(name) ? { code, name } : null;
}

// keys of the single-quiz site, now owned by the old quiz
export function legacyTarget(key: string): string | null {
  if (!key.startsWith('mahiear.')) return null;
  const name = key.slice('mahiear.'.length);
  return (QUIZ_KEYS as readonly string[]).includes(name) ? qkey(name, LEGACY_QUIZ) : null;
}

export function migrateLegacyKeys(storage: Pick<Storage, 'length' | 'key' | 'getItem' | 'setItem' | 'removeItem'>): number {
  const found: string[] = [];
  for (let i = 0; i < storage.length; i++) {
    const k = storage.key(i);
    if (k && legacyTarget(k)) found.push(k);
  }
  let moved = 0;
  for (const k of found) {
    const target = legacyTarget(k)!;
    const text = storage.getItem(k);
    try {
      if (text !== null && storage.getItem(target) === null) {
        storage.setItem(target, text);
        moved++;
      }
      storage.removeItem(k);
    } catch {
      return moved;
    }
  }
  return moved;
}

const isStr = (v: unknown, max: number): v is string => typeof v === 'string' && v.length > 0 && v.length <= max;
const count = (v: unknown): v is number => typeof v === 'number' && Number.isInteger(v) && v >= 0;

export function parseQuizMeta(raw: unknown): QuizMeta | null {
  if (!raw || typeof raw !== 'object') return null;
  const r = raw as Record<string, unknown>;
  if (!isStr(r.code, 64) || !isQuizCode(r.code) || !isStr(r.title, 200)) return null;
  return { code: r.code, title: r.title, finished: r.finished === true, restricted: r.restricted === true };
}

export function parseQuizList(raw: unknown): QuizSummary[] | null {
  if (!raw || typeof raw !== 'object') return null;
  const list = (raw as Record<string, unknown>).quizzes;
  if (!Array.isArray(list) || list.length > 500) return null;
  const out: QuizSummary[] = [];
  const seen = new Set<string>();
  for (const q of list) {
    const meta = parseQuizMeta(q);
    if (!meta || seen.has(meta.code)) return null;
    const r = q as Record<string, unknown>;
    if (!count(r.tracks) || !count(r.works)) return null;
    seen.add(meta.code);
    out.push({ ...meta, tracks: r.tracks, works: r.works });
  }
  return out;
}

export function initQuizList(): void {
  const l = load(LIST_KEY, parseQuizList);
  if (l.status === 'ok') {
    quizList.value = l.value;
    quizListState.value = 'ready';
  }
  void refreshQuizList();
  window.addEventListener('online', () => void refreshQuizList());
}

export async function refreshQuizList(): Promise<void> {
  try {
    const ctrl = new AbortController();
    const t = setTimeout(() => ctrl.abort(), 10_000);
    const res = await fetch('/api/quizzes', { cache: 'no-cache', signal: ctrl.signal });
    clearTimeout(t);
    if (!res.ok) throw new Error(`quizzes status ${res.status}`);
    const list = parseQuizList(await res.json());
    if (!list) throw new Error('quiz list is malformed');
    quizList.value = list;
    quizListState.value = 'ready';
    save(LIST_KEY, list);
  } catch {
    if (!quizList.value) quizListState.value = 'error';
  }
}

export interface Stored {
  manifest: Manifest;
  meta: QuizMeta | null;
}

export function parseStored(raw: unknown, code: string): Stored | null {
  const manifest = parseManifest(raw);
  if (!manifest) return null;
  const meta = parseQuizMeta((raw as Record<string, unknown>).quiz);
  return { manifest, meta: meta && meta.code === code ? meta : null };
}
