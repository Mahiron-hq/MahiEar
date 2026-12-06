import { engine } from './audio/engine';
import { selectQuiz } from './lib/catalogLoader';
import { quiz } from './lib/quizzes';
import { isQuizRoute, parseRoute, type Route } from './lib/routes';
import { FULL_LABEL, RANDOM_LABEL } from './lib/runs';
import { select } from './playlist';
import { leave, resumeRun, run, startRun } from './prep';
import { cat, followHistory, navigate, resolveRoute, savedScreen, screen } from './state';

let waiting: { r: Route; onlyResume: boolean } | null = null;

const needsCatalog = (r: Route) => r.name === 'prep' || r.name === 'finish' || (r.name === 'playlist' && !!r.track);

// onlyResume: open a saved run but never start a new one
export function openRoute(target: Route, replace = false, onlyResume = false): void {
  const r = resolveRoute(target);
  waiting = null;
  if (isQuizRoute(r) && r.quiz) {
    selectQuiz(r.quiz);
    if (needsCatalog(r) && !cat.value) {
      navigate(r, replace);
      waiting = { r, onlyResume };
      return;
    }
  }
  const c = cat.value;
  switch (r.name) {
    case 'prep': {
      if (screen.value.name === 'prep' && run.value?.kind === r.kind && engine.owner.value === 'prep') {
        navigate(r, true);
        return;
      }
      if (resumeRun(r.kind, false, replace)) return;
      if (!onlyResume && r.kind !== 'selective' && c && c.manifest.tracks.length > 0) {
        const label = r.kind === 'full' ? FULL_LABEL : RANDOM_LABEL;
        startRun(r.kind, c.manifest.tracks.map((t) => t.id), label, false, replace);
        return;
      }
      navigate(r.kind === 'selective' ? { name: 'selective', quiz: r.quiz } : { name: 'home', quiz: r.quiz }, true);
      return;
    }
    case 'finish':
      if (!resumeRun(r.kind, false, true)) navigate({ name: 'home', quiz: r.quiz }, true);
      return;
    case 'playlist':
      if (r.track && c && !c.byId.has(r.track)) {
        navigate({ name: 'notfound' }, true);
        return;
      }
      navigate(r, replace);
      if (r.track) select(r.track);
      return;
    default:
      navigate(r, replace);
  }
}

function standalone(): boolean {
  return (
    window.matchMedia?.('(display-mode: standalone)').matches === true ||
    (navigator as Navigator & { standalone?: boolean }).standalone === true
  );
}

export function onCatalogReady(): void {
  const w = waiting;
  if (w && isQuizRoute(w.r) && w.r.quiz === quiz.value && cat.value) openRoute(w.r, true, w.onlyResume);
}

export function openInitialRoute(): void {
  const r = screen.value;
  if ((r.name === 'chooser' || r.name === 'home') && standalone()) {
    const s = savedScreen();
    if (s && s.name === 'prep') {
      openRoute(s, true, true);
      return;
    }
  }
  openRoute(r, true);
}

export function installHistory(): void {
  window.addEventListener('popstate', () => {
    followHistory(() => {
      const r = parseRoute(location.pathname);
      if (screen.value.name === 'prep' && r.name !== 'prep') leave(false);
      openRoute(r, true);
    });
  });
}
