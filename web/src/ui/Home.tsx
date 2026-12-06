import {
  ChartColumn,
  ChevronRight,
  CloudCheck,
  CloudDownload,
  CloudOff,
  FileDown,
  HardDrive,
  ListChecks,
  ListMusic,
  RotateCcw,
  Settings,
  Shuffle,
} from 'lucide-preact';
import { excerpts, times, works } from '../lib/format';
import { offline } from '../lib/offline';
import { quiz, quizMeta } from '../lib/quizzes';
import { FULL_LABEL, RANDOM_LABEL, type RunKind } from '../lib/runs';
import { stats } from '../lib/stats';
import { resumeRun, startRun, unfinished } from '../prep';
import { locked } from '../lib/account';
import { cat, catalogState } from '../state';
import { refresh } from '../lib/catalogLoader';
import { AccessPanel } from './Access';
import { Button, ICON } from './common';
import { Footer, Link } from './Footer';
import { PlayingBars } from './MiniPlayer';
import { confirmAsk } from './confirm';

export function startFull(): void {
  const c = cat.value;
  if (!c) return;
  startRun('full', c.manifest.tracks.map((t) => t.id), FULL_LABEL);
}

export async function startRandom(): Promise<void> {
  const c = cat.value;
  if (!c) return;
  const existing = unfinished('random');
  if (existing) {
    const ok = await confirmAsk(
      'Начать заново вперемешку?',
      `Незавершённый прогон вперемешку (${existing.pos + 1} из ${existing.order.length}) будет сброшен. Полный прогон это не затронет.`,
      'Начать заново',
    );
    if (!ok) return;
  }
  startRun('random', c.manifest.tracks.map((t) => t.id), RANDOM_LABEL);
}

export async function startSelective(ids: string[], label: string): Promise<void> {
  if (ids.length === 0) return;
  const existing = unfinished('selective');
  if (existing) {
    const ok = await confirmAsk(
      'Заменить выборочный прогон?',
      `Незавершённый выборочный прогон (${existing.pos + 1} из ${existing.order.length}) будет удалён. Полный прогон это не затронет.`,
      'Заменить',
    );
    if (!ok) return;
  }
  startRun('selective', ids, label);
}

function OfflineBadge() {
  const o = offline.value;
  const view =
    o.state === 'done'
      ? { icon: <CloudCheck {...ICON} size={16} />, text: 'Доступно офлайн' }
      : o.state === 'downloading'
        ? { icon: <CloudDownload {...ICON} size={16} />, text: `Загружено ${o.done} из ${o.total}` }
        : o.state === 'waiting'
          ? { icon: <CloudOff {...ICON} size={16} />, text: `Загружено ${o.done} из ${o.total}` }
          : o.state === 'quota'
            ? { icon: <HardDrive {...ICON} size={16} />, text: 'Недостаточно места' }
            : null;
  if (!view) return <span class="offline-badge is-empty" />;
  return (
    <span class={`offline-badge is-${o.state}`} role="status">
      {view.icon}
      {view.text}
    </span>
  );
}

export function Home() {
  const c = cat.value;
  const state = catalogState.value;
  const full = c ? unfinished('full') : null;
  const sel = c ? unfinished('selective') : null;
  const rnd = c ? unfinished('random') : null;
  const done = stats.value.completedRuns;
  const meta = quizMeta.value;
  const closed = locked.value;

  const restart = async (kind: RunKind) => {
    const ok = await confirmAsk('Начать заново?', 'Текущий прогон будет сброшен, порядок отрывков составится заново.', 'Начать заново');
    if (ok && kind === 'full') startFull();
  };

  return (
    <div class="screen home">
      <header class="brand">
        <Link to={{ name: 'chooser' }} class="wordmark">
          MahiEar
        </Link>
        {closed ? <span class="offline-badge is-empty" /> : <OfflineBadge />}
      </header>

      <section class="hero">
        <Link to={{ name: 'chooser' }} class="home-quiz-link">
          ← Все викторины
        </Link>
        <h1 class="hero-title">{meta?.title ?? 'Подготовка к музыкальной викторине'}</h1>
        {meta?.finished && <span class="quiz-badge">Подготовка завершена</span>}
        {c ? (
          <p class="hero-meta">
            {excerpts(c.manifest.tracks.length)} · {works(c.manifest.blocks.length)}
          </p>
        ) : (
          <p class="hero-meta">{state === 'error' ? 'Не удалось загрузить список отрывков' : 'Загрузка…'}</p>
        )}

        {closed ? (
          <AccessPanel />
        ) : (
        <div class="hero-actions">
          {state === 'error' && !c ? (
            <Button variant="primary" size="lg" class="wide" onClick={() => void refresh()}>
              Повторить
            </Button>
          ) : c && c.manifest.tracks.length === 0 ? (
            <p class="empty">Отрывки пока не добавлены.</p>
          ) : full ? (
            <>
              <Button variant="primary" size="lg" class="wide" onClick={() => resumeRun('full', true)}>
                <span>
                  Продолжить<span class="wide-only"> подготовку</span>{' '}
                  <span class="nowrap">
                    · {full.pos + 1} из {full.order.length}
                  </span>
                </span>
              </Button>
              <Button variant="ghost" onClick={() => void restart('full')}>
                Начать заново
              </Button>
            </>
          ) : (
            <Button variant="primary" size="lg" class="wide" disabled={!c} onClick={startFull}>
              Начать подготовку
            </Button>
          )}
        </div>
        )}
      </section>

      <nav class="menu" aria-label="Разделы">
        <Link to={{ name: 'selective' }} class="menu-item" disabled={!c || closed}>
          <ListChecks {...ICON} />
          <span class="menu-text">
            <span class="menu-label">Выборочная подготовка</span>
            <span class="menu-hint">Только выбранные композиторы и произведения</span>
          </span>
          <ChevronRight {...ICON} />
        </Link>
        {sel && !closed && (
          <button type="button" class="menu-item is-sub" onClick={() => resumeRun('selective', true)}>
            <RotateCcw {...ICON} size={18} />
            <span class="menu-text">
              <span class="menu-label">
                Продолжить выборочную{' '}
                <span class="nowrap">
                  · {sel.pos + 1} из {sel.order.length}
                </span>
              </span>
              <span class="menu-hint">{sel.label}</span>
            </span>
            <ChevronRight {...ICON} />
          </button>
        )}
        {rnd && !closed ? (
          <button type="button" class="menu-item" onClick={() => resumeRun('random', true)}>
            <Shuffle {...ICON} />
            <span class="menu-text">
              <span class="menu-label">
                Продолжить вперемешку{' '}
                <span class="nowrap">
                  · {rnd.pos + 1} из {rnd.order.length}
                </span>
              </span>
              <span class="menu-hint">Все отрывки, произведения не группируются</span>
            </span>
            <ChevronRight {...ICON} />
          </button>
        ) : (
          <button
            type="button"
            class={`menu-item${c && !closed ? '' : ' is-disabled'}`}
            aria-disabled={!c || closed || undefined}
            onClick={() => {
              if (!closed) void startRandom();
            }}
          >
            <Shuffle {...ICON} />
            <span class="menu-text">
              <span class="menu-label">{RANDOM_LABEL}</span>
              <span class="menu-hint">Все отрывки, произведения не группируются</span>
            </span>
            <ChevronRight {...ICON} />
          </button>
        )}
        {rnd && !closed && (
          <button type="button" class="menu-item is-sub" onClick={() => void startRandom()}>
            <RotateCcw {...ICON} size={18} />
            <span class="menu-text">
              <span class="menu-label">Начать вперемешку заново</span>
            </span>
            <ChevronRight {...ICON} />
          </button>
        )}
        <Link to={{ name: 'playlist' }} class="menu-item" disabled={!c || closed}>
          <ListMusic {...ICON} />
          <span class="menu-text">
            <span class="menu-label">
              Плейлист
              <PlayingBars />
            </span>
            <span class="menu-hint">Все отрывки с названиями</span>
          </span>
          <ChevronRight {...ICON} />
        </Link>
        <a
          href={`/${quiz.value ?? ''}/list.pdf`}
          download
          class={`menu-item${c && c.manifest.tracks.length > 0 ? '' : ' is-disabled'}`}
          aria-disabled={!c || c.manifest.tracks.length === 0 || undefined}
        >
          <FileDown {...ICON} />
          <span class="menu-text">
            <span class="menu-label">Список отрывков (PDF)</span>
            <span class="menu-hint">Скачать для печати</span>
          </span>
          <ChevronRight {...ICON} />
        </a>
        <Link to={{ name: 'stats' }} class="menu-item">
          <ChartColumn {...ICON} />
          <span class="menu-text">
            <span class="menu-label">Статистика</span>
            <span class="menu-hint">
              {done > 0 ? `Полный прогон пройден ${times(done)}` : 'Полных прогонов пока нет'}
            </span>
          </span>
          <ChevronRight {...ICON} />
        </Link>
        <Link to={{ name: 'settings' }} class="menu-item">
          <Settings {...ICON} />
          <span class="menu-text">
            <span class="menu-label">Настройки</span>
          </span>
          <ChevronRight {...ICON} />
        </Link>
      </nav>
      <Footer />
    </div>
  );
}
