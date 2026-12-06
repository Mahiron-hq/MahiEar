import { effect } from '@preact/signals';
import { engine } from '../audio/engine';
import { notice } from '../state';
import { quiz, quizMeta } from './quizzes';

const BEAT_MS = 15_000;

let claimed: string | null = null;
let token = 0;
let beat: ReturnType<typeof setInterval> | undefined;

type Answer = { ok: true } | { ok: false; device: string } | null;

async function send(action: 'claim' | 'release', code: string): Promise<Answer> {
  try {
    const res = await fetch('/api/play', {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action, quiz: code }),
      keepalive: action === 'release',
    });
    if (!res.ok) return null;
    const body = (await res.json()) as { ok?: unknown; device?: unknown };
    if (body.ok === false) return { ok: false, device: typeof body.device === 'string' ? body.device : 'другое устройство' };
    return { ok: true };
  } catch {
    // without the server nothing can be checked, offline copies still play
    return null;
  }
}

async function claim(code: string, first: boolean): Promise<void> {
  const t = ++token;
  claimed = code;
  if (first) engine.hold(true);
  const answer = await send('claim', code);
  if (t !== token) return;
  if (answer && !answer.ok) {
    clearInterval(beat);
    claimed = null;
    engine.pause();
    engine.hold(false);
    notice(
      'Музыка уже играет на другом устройстве',
      `Сейчас она звучит на устройстве «${answer.device}». Закрытые викторины можно слушать только на одном устройстве одновременно: остановите музыку там и запустите здесь снова.`,
    );
    return;
  }
  engine.hold(false);
  if (first) {
    clearInterval(beat);
    beat = setInterval(() => {
      if (claimed) void claim(claimed, false);
    }, BEAT_MS);
  }
}

function release(): void {
  token++;
  clearInterval(beat);
  const code = claimed;
  claimed = null;
  engine.hold(false);
  if (code) void send('release', code);
}

// one Telegram account plays closed quizzes on one device at a time
export function initPlayLock(): void {
  effect(() => {
    const s = engine.status.value;
    const code = quiz.value;
    const restricted = !!quizMeta.value?.restricted;
    const sounding = s === 'loading' || s === 'playing';
    if (sounding && restricted && code) {
      if (claimed !== code) void claim(code, true);
    } else if (claimed) release();
  });
  window.addEventListener('pagehide', () => {
    if (claimed) release();
  });
}
