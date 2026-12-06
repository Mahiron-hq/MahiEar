import { ChevronRight, Lock, Settings, Sparkles } from 'lucide-preact';
import { hasAccess } from '../lib/account';
import { excerpts, works } from '../lib/format';
import { quiz, quizList, quizListState, refreshQuizList } from '../lib/quizzes';
import { Button, ICON } from './common';
import { Footer, Link } from './Footer';
import { PlayingBars } from './MiniPlayer';

export function Chooser() {
  const list = quizList.value;
  const state = quizListState.value;
  return (
    <div class="screen home chooser">
      <header class="brand">
        <span class="wordmark">MahiEar</span>
      </header>

      <section class="hero">
        <h1 class="hero-title">Подготовка к музыкальной викторине</h1>
        <p class="hero-meta">
          {list ? 'Выберите викторину' : state === 'error' ? 'Не удалось загрузить список викторин' : 'Загрузка…'}
        </p>
        {!list && state === 'error' && (
          <div class="hero-actions">
            <Button variant="primary" size="lg" class="wide" onClick={() => void refreshQuizList()}>
              Повторить
            </Button>
          </div>
        )}
      </section>

      <div class="chooser-menus">
        {list && (
          <nav class="menu" aria-label="Викторины">
            {list.length === 0 && <p class="empty">Викторины пока не добавлены.</p>}
            {list.map((q) => (
              <Link key={q.code} to={{ name: 'home', quiz: q.code }} class="menu-item quiz-card">
                <span class="menu-text">
                  <span class="menu-label">
                    {q.title}
                    {q.code === quiz.value && <PlayingBars />}
                  </span>
                  <span class="menu-hint">
                    {q.tracks > 0 ? `${excerpts(q.tracks)} · ${works(q.works)}` : 'Отрывки пока не добавлены'}
                  </span>
                  {q.finished && <span class="quiz-badge">Подготовка завершена</span>}
                  {q.restricted && !hasAccess(q.code) && (
                    <span class="quiz-badge is-locked">
                      <Lock {...ICON} size={13} />
                      По доступу
                    </span>
                  )}
                </span>
                <ChevronRight {...ICON} />
              </Link>
            ))}
          </nav>
        )}

        <nav class="menu" aria-label="Разделы">
          <Link to={{ name: 'settings' }} class="menu-item">
            <Settings {...ICON} />
            <span class="menu-text">
              <span class="menu-label">Настройки</span>
            </span>
            <ChevronRight {...ICON} />
          </Link>
          <Link to={{ name: 'order' }} class="menu-item">
            <Sparkles {...ICON} />
            <span class="menu-text">
              <span class="menu-label">Заказать подготовку к своей викторине</span>
              <span class="menu-hint">Такой же тренажёр под ваш список произведений</span>
            </span>
            <ChevronRight {...ICON} />
          </Link>
        </nav>
      </div>
      <Footer />
    </div>
  );
}
