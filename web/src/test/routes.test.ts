import { describe, expect, it } from 'vitest';
import { isQuizCode, LEGACY_QUIZ, normalizePath, parseRoute, pathFor, titleFor, type Route } from '../lib/routes';
import swSource from '../sw.ts?raw';

const id = 'a'.repeat(24);
const Q = 'mendelssohn-schumann-berlioz';

const quizRoutes = (quiz: string): Route[] => [
  { name: 'home', quiz },
  { name: 'prep', kind: 'full', quiz },
  { name: 'prep', kind: 'selective', quiz },
  { name: 'prep', kind: 'random', quiz },
  { name: 'finish', kind: 'full', quiz },
  { name: 'finish', kind: 'selective', quiz },
  { name: 'finish', kind: 'random', quiz },
  { name: 'selective', quiz },
  { name: 'playlist', quiz },
  { name: 'playlist', track: id, quiz },
  { name: 'stats', quiz },
];

describe('routes', () => {
  it('round-trips every screen of every quiz', () => {
    const all: Route[] = [
      { name: 'chooser' },
      { name: 'settings' },
      { name: 'data' },
      { name: 'order' },
      ...quizRoutes(Q),
      ...quizRoutes(LEGACY_QUIZ),
      ...quizRoutes('x'),
      ...quizRoutes('a1-b2-c3'),
    ];
    for (const r of all) expect(parseRoute(pathFor(r))).toEqual(r);
  });

  it('puts every quiz screen under the quiz address', () => {
    expect(pathFor({ name: 'home', quiz: Q })).toBe(`/${Q}`);
    expect(pathFor({ name: 'prep', kind: 'full', quiz: Q })).toBe(`/${Q}/prep`);
    expect(pathFor({ name: 'finish', kind: 'random', quiz: Q })).toBe(`/${Q}/prep/random/result`);
    expect(pathFor({ name: 'playlist', track: id, quiz: Q })).toBe(`/${Q}/playlist/${id}`);
    expect(pathFor({ name: 'stats', quiz: Q })).toBe(`/${Q}/stats`);
  });

  it('fills a missing quiz from the current one, then from the old quiz', () => {
    expect(pathFor({ name: 'playlist' }, Q)).toBe(`/${Q}/playlist`);
    expect(pathFor({ name: 'home' })).toBe(`/${LEGACY_QUIZ}`);
    expect(pathFor({ name: 'settings' }, Q)).toBe('/settings');
  });

  it('opens the old single-quiz addresses in the old quiz', () => {
    expect(parseRoute('/prep')).toEqual({ name: 'prep', kind: 'full', quiz: LEGACY_QUIZ });
    expect(parseRoute('/prep/random/result/')).toEqual({ name: 'finish', kind: 'random', quiz: LEGACY_QUIZ });
    expect(parseRoute('/select')).toEqual({ name: 'selective', quiz: LEGACY_QUIZ });
    expect(parseRoute('/stats')).toEqual({ name: 'stats', quiz: LEGACY_QUIZ });
    expect(parseRoute(`/playlist/${id}`)).toEqual({ name: 'playlist', track: id, quiz: LEGACY_QUIZ });
    expect(parseRoute('/')).toEqual({ name: 'chooser' });
  });

  it('tolerates trailing slashes, queries and index.html', () => {
    expect(parseRoute(`/${Q}/playlist/`)).toEqual({ name: 'playlist', quiz: Q });
    expect(parseRoute(`/${Q}/?from=x#top`)).toEqual({ name: 'home', quiz: Q });
    expect(parseRoute('/settings?x=1#y')).toEqual({ name: 'settings' });
    expect(parseRoute('/index.html')).toEqual({ name: 'chooser' });
    expect(parseRoute('')).toEqual({ name: 'chooser' });
    expect(normalizePath('/')).toBe('/');
  });

  it('marks everything else as not found', () => {
    for (const p of [
      '/prep/123',
      '/playlist/xyz',
      `/playlist/${id}/extra`,
      `/playlist/${id.toUpperCase()}`,
      '/PLAYLIST',
      '/data/x',
      '/settings/x',
      '/order/x',
      `/${Q}/settings`,
      `/${Q}/order`,
      `/${Q}/prep/x`,
      `/${Q}/list.pdf`,
      `/${Q}/${Q}`,
      '/Weber-Schubert',
      '/weber_schubert',
      '/-x',
      '/x-',
      '/x--y',
      '/api',
      '/api/quizzes',
      '/a',
      '/assets',
      '/prep/select',
      '/well-known',
      '/.well-known/security.txt',
      '/index',
      '/admin/stats',
      `/${'x'.repeat(65)}`,
      '/%D0%B2%D0%B5%D0%B1%D0%B5%D1%80',
      '/вебер',
      '/x y',
    ])
      expect(parseRoute(p), p).toEqual({ name: 'notfound' });
  });

  it('accepts only lowercase codes that do not collide with site addresses', () => {
    expect(isQuizCode(LEGACY_QUIZ)).toBe(true);
    expect(isQuizCode(Q)).toBe(true);
    expect(isQuizCode('x'.repeat(64))).toBe(true);
    for (const bad of ['', 'x'.repeat(65), 'prep', 'order', 'settings', 'a', 'api', 'A', 'x_y', 'x.y', '-', '1-', 'ё'])
      expect(isQuizCode(bad), bad).toBe(false);
  });

  it('titles name the quiz', () => {
    expect(titleFor({ name: 'home', quiz: Q }, 'Мендельсон, Шуман, Берлиоз')).toBe('MahiEar · Мендельсон, Шуман, Берлиоз');
    expect(titleFor({ name: 'playlist', quiz: Q }, 'Вебер и Шуберт')).toBe('Плейлист · MahiEar · Вебер и Шуберт');
    expect(titleFor({ name: 'prep', kind: 'full', quiz: Q }, null)).toBe('Подготовка · MahiEar');
    expect(titleFor({ name: 'home', quiz: Q }, null)).toBe('MahiEar');
    expect(titleFor({ name: 'chooser' }, 'ignored')).toBe('MahiEar · Подготовка к музыкальной викторине');
    expect(titleFor({ name: 'settings' }, 'ignored')).toBe('Настройки · MahiEar');
  });
});

describe('service worker route list', () => {
  it('matches the app router', () => {
    const m = /const APP_ROUTE =\s*\/(.+)\/;/.exec(swSource);
    expect(m).not.toBeNull();
    const re = new RegExp(m![1]!);
    const paths = [
      '/',
      '/index.html',
      '/settings',
      '/data',
      '/order',
      '/order/',
      '/prep',
      '/prep/',
      '/prep/selective',
      '/prep/random',
      '/prep/result',
      '/prep/selective/result',
      '/prep/random/result',
      '/select',
      '/playlist',
      `/playlist/${id}`,
      '/stats',
      '/wdsf',
      '/prep/x',
      '/playlist/abc',
      '/assets/x.js',
      '/assets',
      '/a',
      '/api',
      '/data/more',
      '/Settings',
      '/prep/select',
      '/index',
      `/${'x'.repeat(64)}`,
      `/${'x'.repeat(65)}`,
      '/x--y',
      '/-x',
      `/${'x'.repeat(64)}/playlist`,
      ...quizRoutes(Q).map((r) => pathFor(r)),
      ...quizRoutes(LEGACY_QUIZ).map((r) => `${pathFor(r)}/`),
      `/${Q}/list.pdf`,
      `/${Q}/settings`,
      `/${Q}/prep/x`,
      `/${Q}/playlist/${id}/x`,
      '/settings-x',
      '/order-form/prep',
      '/stats/prep',
    ];
    for (const p of paths) expect(re.test(p), p).toBe(parseRoute(p).name !== 'notfound');
  });
});
