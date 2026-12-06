import { Lock, LockOpen } from 'lucide-preact';
import { useEffect } from 'preact/hooks';
import {
  account,
  accountState,
  cancelLogin,
  login,
  logout,
  refreshAccount,
  requestAccess,
  startLogin,
  type Device,
} from '../lib/account';
import { quiz, quizMeta } from '../lib/quizzes';
import { navigate, toast } from '../state';
import { Button, ICON, TopBar } from './common';
import { confirmAsk } from './confirm';
import { Footer } from './Footer';

const CONTACT = 'https://t.me/mahiron_hq';

function botName(url: string | null): string {
  const m = url ? /^https:\/\/t\.me\/([A-Za-z0-9_]+)/.exec(url) : null;
  return m ? `@${m[1]}` : 'бота';
}

async function copyCode(code: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(code);
    toast('Код скопирован');
  } catch {
    toast('Не удалось скопировать, перепишите код вручную');
  }
}

// the Telegram step, shared by the quiz screens and the settings
function LoginFlow({ code, label = 'Войти через Telegram' }: { code: string | null; label?: string }) {
  const l = login.value;
  if (l.state === 'waiting' && l.url) {
    return (
      <>
        <p class="access-text">
          Нажмите «Открыть Telegram» и подтвердите вход в {botName(l.url)}. Страница продолжит сама.
        </p>
        <div class="access-actions">
          <a class="btn btn-primary btn-lg wide" href={l.url} target="_blank" rel="noopener noreferrer">
            Открыть Telegram
          </a>
        </div>
        {l.code && (
          <div class="login-code">
            <p class="access-text">Если чат с ботом уже был открыт и ничего не пришло, отправьте боту этот код:</p>
            <div class="login-code-row">
              <code class="login-code-value">{l.code}</code>
              <Button size="sm" onClick={() => void copyCode(l.code!)}>
                Скопировать
              </Button>
            </div>
          </div>
        )}
        <div class="access-actions">
          <Button variant="ghost" onClick={cancelLogin}>
            Отмена
          </Button>
        </div>
      </>
    );
  }
  const message =
    l.state === 'expired'
      ? 'Ссылка для входа устарела. Попробуйте ещё раз.'
      : l.state === 'cancelled'
        ? 'Вход отменён.'
        : l.state === 'failed'
          ? navigator.onLine === false
            ? 'Нет соединения с интернетом.'
            : 'Не удалось начать вход. Попробуйте ещё раз чуть позже.'
          : null;
  return (
    <>
      {message && <p class="access-text access-note">{message}</p>}
      <div class="access-actions">
        <Button
          variant="primary"
          size="lg"
          class="wide"
          disabled={l.state === 'starting'}
          onClick={() => void startLogin(code)}
        >
          {l.state === 'starting' ? 'Подождите…' : label}
        </Button>
      </div>
    </>
  );
}

export function AccessPanel() {
  const a = account.value;
  const code = quiz.value;
  const state = code ? a?.access[code] : undefined;

  useEffect(() => {
    if (state !== 'pending') return;
    const t = setInterval(() => {
      if (document.visibilityState === 'visible') void refreshAccount();
    }, 20_000);
    return () => clearInterval(t);
  }, [state]);

  let title: string;
  let body;
  if (!a && accountState.value === 'loading') {
    title = 'Проверка доступа…';
    body = null;
  } else if (!a) {
    title = 'Нет соединения';
    body = <p class="access-text">Без интернета проверить доступ нельзя. Подключитесь к сети и попробуйте снова.</p>;
  } else if (!a.user) {
    title = 'Вход через Telegram';
    body = a.login ? (
      <>
        <p class="access-text">Эта викторина открыта по приглашению. Войдите через Telegram, чтобы открыть её или запросить доступ.</p>
        <LoginFlow code={code} />
        <p class="access-hint">Сайт получит только ваш Telegram id и имя. Пароль не нужен.</p>
      </>
    ) : (
      <p class="access-text">Эта викторина открыта по приглашению. Вход временно недоступен, попробуйте позже.</p>
    );
  } else if (state === 'pending') {
    title = 'Запрос отправлен';
    body = <p class="access-text">Когда доступ откроют, бот пришлёт сообщение, а эта страница обновится сама.</p>;
  } else if (state === 'denied') {
    title = 'В доступе отказано';
    body = (
      <p class="access-text">
        Если это ошибка, напишите в{' '}
        <a href={CONTACT} target="_blank" rel="noopener noreferrer">
          t.me/mahiron_hq
        </a>
        .
      </p>
    );
  } else {
    title = 'Доступа пока нет';
    body = (
      <>
        <p class="access-text">Вы вошли как {a.user.name}. Запросите доступ, и вам ответят в Telegram.</p>
        <div class="access-actions">
          <Button
            variant="primary"
            size="lg"
            class="wide"
            onClick={async () => {
              if (!code) return;
              const s = await requestAccess(code);
              if (!s) toast('Не удалось отправить запрос, попробуйте ещё раз');
            }}
          >
            Запросить доступ
          </Button>
        </div>
      </>
    );
  }

  return (
    <div class="access-panel" role="region" aria-label="Доступ к викторине">
      <p class="access-title">
        <Lock {...ICON} size={18} />
        {title}
      </p>
      {body}
    </div>
  );
}

// a closed quiz screen opened by its address
export function LockedScreen() {
  return (
    <div class="screen locked">
      <TopBar title={quizMeta.value?.title} onBack={() => navigate({ name: 'home' })} />
      <AccessPanel />
      <Footer />
    </div>
  );
}

function seenText(d: Device): string {
  if (d.current) return 'это устройство';
  const t = new Date(d.seen * 1000);
  if (Number.isNaN(t.getTime())) return '';
  return `последний вход ${t.toLocaleDateString('ru-RU', { day: 'numeric', month: 'long' })} в ${t.toLocaleTimeString('ru-RU', {
    hour: '2-digit',
    minute: '2-digit',
  })}`;
}

async function signOut(target: number | 'current' | 'all', ask: [string, string] | null): Promise<void> {
  if (ask) {
    const ok = await confirmAsk(ask[0], ask[1], 'Выйти');
    if (!ok) return;
  }
  if (await logout(target)) toast(target === 'all' ? 'Вы вышли на всех устройствах' : 'Готово');
  else toast('Не удалось выйти, проверьте соединение');
}

export function AccountSection({ show }: { show: boolean }) {
  const a = account.value;
  if (!a?.user && !show) return null;
  return (
    <section class="group">
      <h2 class="section-title">Аккаунт Telegram</h2>
      {a?.user ? (
        <>
          <div class="row column">
            <span class="row-label">
              <LockOpen {...ICON} size={16} /> Вы вошли как {a.user.name}
              {a.user.username ? ` (@${a.user.username})` : ''}
            </span>
            <span class="row-hint">Одновременно можно войти не больше чем на трёх устройствах.</span>
          </div>
          <ul class="devices">
            {a.sessions.map((d) => (
              <li class="device" key={d.id}>
                <span class="device-text">
                  <span class="device-name">{d.device}</span>
                  <span class="device-hint">{seenText(d)}</span>
                </span>
                <Button
                  size="sm"
                  onClick={() =>
                    void signOut(
                      d.current ? 'current' : d.id,
                      d.current ? ['Выйти на этом устройстве?', 'Закрытые викторины здесь станут недоступны до следующего входа.'] : null,
                    )
                  }
                >
                  Выйти
                </Button>
              </li>
            ))}
          </ul>
          <div class="row-actions">
            <Button
              onClick={() =>
                void signOut('all', ['Выйти на всех устройствах?', 'Чтобы снова открыть закрытые викторины, нужно будет войти заново.'])
              }
            >
              Выйти на всех устройствах
            </Button>
          </div>
        </>
      ) : a?.login ? (
        <div class="row column">
          <span class="row-hint">Вход нужен только для закрытых викторин.</span>
          <LoginFlow code={null} />
        </div>
      ) : (
        <p class="row-hint">Вход через Telegram сейчас недоступен.</p>
      )}
    </section>
  );
}
