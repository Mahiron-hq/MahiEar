import { computed, signal } from '@preact/signals';
import { load, remove, save } from './storage';
import { quiz, quizMeta } from './quizzes';

export type AccessState = 'granted' | 'pending' | 'denied';

export interface Device {
  id: number;
  device: string;
  seen: number;
  current: boolean;
}

export interface Account {
  login: boolean;
  user: { name: string; username: string | null } | null;
  access: Record<string, AccessState>;
  sessions: Device[];
}

export type LoginState = 'idle' | 'starting' | 'waiting' | 'expired' | 'cancelled' | 'failed';

// last known answer, so closed quizzes keep working offline
export const account = signal<Account | null>(null);
export const accountState = signal<'loading' | 'ready' | 'offline'>('loading');
export const login = signal<{ state: LoginState; url: string | null; code: string | null }>({ state: 'idle', url: null, code: null });

const KEY = 'mahiear.account.v1';
const PENDING_KEY = 'mahiear.login.v1';
const POLL_MS = 2000;
const LOGIN_MS = 5 * 60_000;

const isState = (v: unknown): v is AccessState => v === 'granted' || v === 'pending' || v === 'denied';

export function parseAccount(raw: unknown): Account | null {
  if (!raw || typeof raw !== 'object') return null;
  const r = raw as Record<string, unknown>;
  const access: Record<string, AccessState> = {};
  if (r.access && typeof r.access === 'object') {
    for (const [k, v] of Object.entries(r.access as Record<string, unknown>)) if (isState(v)) access[k] = v;
  }
  let user: Account['user'] = null;
  if (r.user && typeof r.user === 'object') {
    const u = r.user as Record<string, unknown>;
    if (typeof u.name === 'string' && u.name.length > 0)
      user = { name: u.name.slice(0, 200), username: typeof u.username === 'string' ? u.username.slice(0, 64) : null };
  }
  const sessions: Device[] = [];
  if (Array.isArray(r.sessions)) {
    for (const s of r.sessions.slice(0, 10)) {
      if (!s || typeof s !== 'object') continue;
      const d = s as Record<string, unknown>;
      if (typeof d.id === 'number' && typeof d.device === 'string' && typeof d.seen === 'number')
        sessions.push({ id: d.id, device: d.device.slice(0, 100), seen: d.seen, current: d.current === true });
    }
  }
  return { login: r.login === true, user, access: user ? access : {}, sessions: user ? sessions : [] };
}

export interface PendingLogin {
  url: string;
  code: string | null;
  started: number;
}

const isCode = (v: unknown): v is string => typeof v === 'string' && /^[A-Z0-9-]{4,12}$/.test(v);

// a login started before a reload or in another tab, while it can still be confirmed
export function parsePending(raw: unknown, now = Date.now()): PendingLogin | null {
  if (!raw || typeof raw !== 'object') return null;
  const r = raw as Record<string, unknown>;
  if (typeof r.url !== 'string' || !r.url.startsWith('https://t.me/') || r.url.length > 200) return null;
  if (typeof r.started !== 'number' || r.started > now || now - r.started > LOGIN_MS) return null;
  return { url: r.url, code: isCode(r.code) ? r.code : null, started: r.started };
}

export function hasAccess(code: string | null, a: Account | null = account.value): boolean {
  return !!code && a?.access[code] === 'granted';
}

// the open quiz is closed to this visitor
export const locked = computed(() => !!quizMeta.value?.restricted && !hasAccess(quiz.value));

function store(a: Account | null): void {
  if (a?.user) save(KEY, { login: a.login, user: a.user, access: a.access, sessions: [] });
  else remove(KEY);
}

const listeners: Array<(prev: Account | null, next: Account | null) => void> = [];

export function onAccountChange(fn: (prev: Account | null, next: Account | null) => void): void {
  listeners.push(fn);
}

function set(next: Account | null): void {
  const prev = account.value;
  account.value = next;
  for (const fn of listeners) fn(prev, next);
}

export function initAccount(): void {
  const l = load(KEY, parseAccount);
  if (l.status === 'ok') account.value = l.value;
  resumeLogin();
  void refreshAccount();
  window.addEventListener('online', () => void refreshAccount());
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState !== 'visible') return;
    if (login.value.state === 'waiting') void pollLogin();
    void refreshAccount();
  });
  setInterval(() => void refreshAccount(), 10 * 60_000);
}

export async function refreshAccount(): Promise<void> {
  try {
    const res = await fetch('/api/me', { cache: 'no-store', credentials: 'same-origin' });
    if (!res.ok) throw new Error(`me status ${res.status}`);
    const a = parseAccount(await res.json());
    if (!a) throw new Error('account is malformed');
    store(a);
    set(a);
    accountState.value = 'ready';
  } catch {
    accountState.value = account.value ? 'ready' : 'offline';
  }
}

async function post(url: string, body: unknown): Promise<Response> {
  return fetch(url, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
}

let pollTimer: ReturnType<typeof setTimeout> | undefined;
let loginStarted = 0;

function resumeLogin(): void {
  const p = load(PENDING_KEY, (raw) => parsePending(raw));
  if (p.status !== 'ok' || account.value?.user) {
    if (p.status !== 'missing') remove(PENDING_KEY);
    return;
  }
  loginStarted = p.value.started;
  login.value = { state: 'waiting', url: p.value.url, code: p.value.code };
  void pollLogin();
}

function endLogin(state: LoginState): void {
  clearTimeout(pollTimer);
  remove(PENDING_KEY);
  login.value = { state, url: null, code: null };
}

export async function startLogin(code: string | null): Promise<void> {
  endLogin('starting');
  try {
    const res = await post('/api/auth/start', code ? { quiz: code } : {});
    if (!res.ok) throw new Error(`start status ${res.status}`);
    const body = (await res.json()) as { url?: unknown; code?: unknown };
    if (typeof body.url !== 'string' || !body.url.startsWith('https://t.me/')) throw new Error('bad login url');
    const typed = isCode(body.code) ? body.code : null;
    loginStarted = Date.now();
    save(PENDING_KEY, { url: body.url, code: typed, started: loginStarted });
    login.value = { state: 'waiting', url: body.url, code: typed };
    pollTimer = setTimeout(() => void pollLogin(), POLL_MS);
  } catch {
    endLogin('failed');
  }
}

export function cancelLogin(): void {
  endLogin('idle');
}

export async function pollLogin(): Promise<void> {
  clearTimeout(pollTimer);
  if (login.value.state !== 'waiting') return;
  if (Date.now() - loginStarted > LOGIN_MS + 30_000) {
    endLogin('expired');
    return;
  }
  let state = 'waiting';
  try {
    const res = await post('/api/auth/poll', {});
    if (res.ok) state = String(((await res.json()) as { state?: unknown }).state ?? 'waiting');
  } catch {
    state = 'waiting';
  }
  if (login.value.state !== 'waiting') return;
  if (state === 'ok') {
    endLogin('idle');
    await refreshAccount();
  } else if (state === 'cancelled' || state === 'expired') {
    // another tab may have finished this login already
    await refreshAccount();
    if (login.value.state !== 'waiting') return;
    endLogin(account.value?.user ? 'idle' : state);
  } else if (document.visibilityState === 'visible') {
    pollTimer = setTimeout(() => void pollLogin(), POLL_MS);
  }
}

export async function logout(target: number | 'current' | 'all'): Promise<boolean> {
  try {
    const res = await post('/api/auth/logout', { target });
    if (!res.ok && res.status !== 401) return false;
  } catch {
    return false;
  }
  await refreshAccount();
  return true;
}

export async function requestAccess(code: string): Promise<AccessState | null> {
  try {
    const res = await post('/api/access/request', { quiz: code });
    if (res.status === 401) {
      await refreshAccount();
      return null;
    }
    if (!res.ok) return null;
    const s = ((await res.json()) as { state?: unknown }).state;
    await refreshAccount();
    return isState(s) ? s : null;
  } catch {
    return null;
  }
}
