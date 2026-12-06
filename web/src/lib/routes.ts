export type RunKindRoute = 'full' | 'selective' | 'random';

export const LEGACY_QUIZ = 'weber-schubert';

// a missing quiz means the quiz of the current screen
export type Route =
  | { name: 'chooser' }
  | { name: 'home'; quiz?: string }
  | { name: 'prep'; kind: RunKindRoute; quiz?: string }
  | { name: 'finish'; kind: RunKindRoute; quiz?: string }
  | { name: 'selective'; quiz?: string }
  | { name: 'playlist'; track?: string; quiz?: string }
  | { name: 'stats'; quiz?: string }
  | { name: 'settings' }
  | { name: 'data' }
  | { name: 'order' }
  | { name: 'notfound' };

export type QuizRoute = Extract<Route, { quiz?: string }>;

const TRACK = /^[0-9a-f]{24}$/;
const CODE = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;
// keep in sync with server/src/quiz.rs
const RESERVED = new Set([
  'a', 'api', 'assets', 'errors', 'icons', 'prep', 'select', 'playlist', 'stats', 'settings', 'data', 'order', 'index',
  'admin', 'static', 'well-known',
]);

export function isQuizCode(s: string): boolean {
  return s.length <= 64 && CODE.test(s) && !RESERVED.has(s);
}

export function isQuizRoute(r: Route): r is QuizRoute {
  return r.name === 'home' || r.name === 'prep' || r.name === 'finish' || r.name === 'selective' || r.name === 'playlist' || r.name === 'stats';
}

export function normalizePath(path: string): string {
  const p = path.split(/[?#]/)[0] ?? '/';
  if (p === '/index.html') return '/';
  return p.length > 1 && p.endsWith('/') ? p.slice(0, -1) : p || '/';
}

function quizView(sub: string, quiz: string): Route | null {
  switch (sub) {
    case '':
      return { name: 'home', quiz };
    case '/prep':
      return { name: 'prep', kind: 'full', quiz };
    case '/prep/selective':
      return { name: 'prep', kind: 'selective', quiz };
    case '/prep/random':
      return { name: 'prep', kind: 'random', quiz };
    case '/prep/result':
      return { name: 'finish', kind: 'full', quiz };
    case '/prep/selective/result':
      return { name: 'finish', kind: 'selective', quiz };
    case '/prep/random/result':
      return { name: 'finish', kind: 'random', quiz };
    case '/select':
      return { name: 'selective', quiz };
    case '/playlist':
      return { name: 'playlist', quiz };
    case '/stats':
      return { name: 'stats', quiz };
  }
  const m = /^\/playlist\/([^/]+)$/.exec(sub);
  if (m && TRACK.test(m[1]!)) return { name: 'playlist', track: m[1]!, quiz };
  return null;
}

export function parseRoute(path: string): Route {
  const p = normalizePath(path);
  switch (p) {
    case '/':
      return { name: 'chooser' };
    case '/settings':
      return { name: 'settings' };
    case '/data':
      return { name: 'data' };
    case '/order':
      return { name: 'order' };
  }
  // addresses of the single-quiz site belong to the old quiz
  const legacy = quizView(p, LEGACY_QUIZ);
  if (legacy) return legacy;
  const m = /^\/([^/]+)(\/.*)?$/.exec(p);
  if (m && isQuizCode(m[1]!)) return quizView(m[2] ?? '', m[1]!) ?? { name: 'notfound' };
  return { name: 'notfound' };
}

export function pathFor(r: Route, current: string | null = null): string {
  if (isQuizRoute(r)) {
    const base = `/${r.quiz ?? current ?? LEGACY_QUIZ}`;
    switch (r.name) {
      case 'home':
        return base;
      case 'prep':
        return r.kind === 'full' ? `${base}/prep` : `${base}/prep/${r.kind}`;
      case 'finish':
        return r.kind === 'full' ? `${base}/prep/result` : `${base}/prep/${r.kind}/result`;
      case 'selective':
        return `${base}/select`;
      case 'playlist':
        return r.track ? `${base}/playlist/${r.track}` : `${base}/playlist`;
      case 'stats':
        return `${base}/stats`;
    }
  }
  switch (r.name) {
    case 'chooser':
      return '/';
    case 'settings':
      return '/settings';
    case 'data':
      return '/data';
    case 'order':
      return '/order';
    default:
      return typeof location === 'undefined' ? '/' : location.pathname;
  }
}

const TITLES: Record<Route['name'], string> = {
  chooser: 'MahiEar · Подготовка к музыкальной викторине',
  home: 'MahiEar',
  prep: 'Подготовка',
  finish: 'Итоги',
  selective: 'Выборочная подготовка',
  playlist: 'Плейлист',
  stats: 'Статистика',
  settings: 'Настройки · MahiEar',
  data: 'О данных · MahiEar',
  order: 'Заказать подготовку · MahiEar',
  notfound: 'Страница не найдена · MahiEar',
};

export function titleFor(r: Route, quizTitle: string | null = null): string {
  if (!isQuizRoute(r)) return TITLES[r.name];
  const brand = quizTitle ? `MahiEar · ${quizTitle}` : 'MahiEar';
  return r.name === 'home' ? brand : `${TITLES[r.name]} · ${brand}`;
}
