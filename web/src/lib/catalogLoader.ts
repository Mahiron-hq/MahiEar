import { engine } from '../audio/engine';
import { cat, catalogState, screen, settings, updateSettings } from '../state';
import { hasAccess } from './account';
import { reportError } from './log';
import { catalog, type Manifest } from './manifest';
import { syncOffline } from './offline';
import { parseStored, qkey, quiz, quizList, quizMeta, splitQuizKey, type QuizMeta, type Stored } from './quizzes';
import { load, remove, save, storedKeys } from './storage';

let pending: Stored | null = null;
let onApply: (prev: Manifest | null, next: Manifest) => void = () => undefined;
let onSwitch: () => void = () => undefined;
let retry = 0;
let timer: ReturnType<typeof setTimeout> | undefined;

export function initCatalog(applied: (prev: Manifest | null, next: Manifest) => void, switched: () => void): void {
  onApply = applied;
  onSwitch = switched;
  window.addEventListener('online', () => void refresh());
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') void refresh();
  });
  setInterval(() => void refresh(), 10 * 60_000);
}

function listedMeta(code: string): QuizMeta | null {
  const q = quizList.value?.find((x) => x.code === code);
  return q ? { code: q.code, title: q.title, finished: q.finished, restricted: q.restricted } : null;
}

export function selectQuiz(code: string): void {
  if (quiz.value === code) return;
  clearTimeout(timer);
  pending = null;
  retry = 0;
  quiz.value = code;
  quizMeta.value = listedMeta(code);
  cat.value = null;
  catalogState.value = 'loading';
  onSwitch();
  const cached = load(qkey('manifest.v1'), (raw) => parseStored(raw, code));
  if (cached.status === 'ok') apply(cached.value, false);
  void refresh();
}

export async function refresh(): Promise<void> {
  const code = quiz.value;
  if (!code) return;
  clearTimeout(timer);
  try {
    const ctrl = new AbortController();
    const t = setTimeout(() => ctrl.abort(), 10_000);
    const res = await fetch(`/api/quizzes/${encodeURIComponent(code)}/manifest`, { cache: 'no-cache', signal: ctrl.signal });
    clearTimeout(t);
    if (quiz.value !== code) return;
    if (res.status === 404) {
      gone(code);
      return;
    }
    if (!res.ok) throw new Error(`manifest status ${res.status}`);
    const raw: unknown = await res.json();
    if (quiz.value !== code) return;
    const next = parseStored(raw, code);
    if (!next) throw new Error('manifest is malformed');
    retry = 0;
    const cur = cat.value?.manifest;
    if (!cur) apply(next, true);
    else if (cur.version !== next.manifest.version) {
      pending = next;
      applyPendingIfSafe();
    } else if (next.meta && JSON.stringify(next.meta) !== JSON.stringify(quizMeta.value)) {
      quizMeta.value = next.meta;
      save(qkey('manifest.v1'), { ...next.manifest, quiz: next.meta });
    }
  } catch (e) {
    if (quiz.value !== code) return;
    if (!(e instanceof DOMException && e.name === 'AbortError') && navigator.onLine !== false)
      reportError(e, 'manifest.fetch');
    if (!cat.value) {
      catalogState.value = 'error';
      retry++;
      timer = setTimeout(() => void refresh(), Math.min(60_000, 2000 * 2 ** retry));
    }
  }
}

// the quiz was removed or hidden on the server
function gone(code: string): void {
  pending = null;
  remove(qkey('manifest.v1', code));
  if (engine.owner.value) engine.stop();
  cat.value = null;
  catalogState.value = 'missing';
  void syncOffline(offlineIds(), settings.value.offline);
}

export function applyPendingIfSafe(): void {
  if (!pending) return;
  const s = screen.value.name;
  const busy = s === 'prep' || s === 'finish' || s === 'playlist' || engine.playing;
  if (busy) return;
  const next = pending;
  pending = null;
  apply(next, true);
}

function apply(s: Stored, persist: boolean): void {
  const prev = cat.value?.manifest ?? null;
  try {
    cat.value = catalog(s.manifest);
    if (s.meta) quizMeta.value = s.meta;
    catalogState.value = 'ready';
    if (persist) save(qkey('manifest.v1'), s.meta ? { ...s.manifest, quiz: s.meta } : s.manifest);
    updateSettings({});
    onApply(prev, s.manifest);
    void syncOffline(offlineIds(), settings.value.offline);
  } catch (e) {
    reportError(e, 'manifest.apply');
  }
}

// closed quizzes stay on the device only while there is access
export function offlineIds(): string[] {
  const ids: string[] = [];
  for (const k of storedKeys()) {
    const q = splitQuizKey(k);
    if (!q || q.name !== 'manifest.v1' || q.code === quiz.value) continue;
    const code = q.code;
    const l = load(k, (raw) => parseStored(raw, code));
    if (l.status === 'ok' && !(l.value.meta?.restricted && !hasAccess(code)))
      ids.push(...l.value.manifest.tracks.map((t) => t.id));
  }
  const own = quizMeta.value?.restricted && !hasAccess(quiz.value) ? [] : (cat.value?.manifest.tracks.map((t) => t.id) ?? []);
  return [...own, ...ids];
}
