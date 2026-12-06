import { describe, expect, it } from 'vitest';
import {
  legacyTarget,
  migrateLegacyKeys,
  parseQuizList,
  parseQuizMeta,
  parseStored,
  qkey,
  QUIZ_KEYS,
  splitQuizKey,
} from '../lib/quizzes';
import { LEGACY_QUIZ } from '../lib/routes';

class MemoryStorage {
  map = new Map<string, string>();
  failOn: string | null = null;
  get length() {
    return this.map.size;
  }
  key(i: number) {
    return [...this.map.keys()][i] ?? null;
  }
  getItem(k: string) {
    return this.map.get(k) ?? null;
  }
  setItem(k: string, v: string) {
    if (k === this.failOn) throw new DOMException('full', 'QuotaExceededError');
    this.map.set(k, v);
  }
  removeItem(k: string) {
    this.map.delete(k);
  }
}

const id = (n: number) => n.toString(16).padStart(24, '0');
const manifest = {
  version: 'v1',
  tracks: [{ id: id(1), composer: 'Шуман', work: 'Карнавал', duration: 30, gain: 0 }],
  blocks: [{ composer: 'Шуман', work: 'Карнавал', tracks: [id(1)] }],
};

describe('per-quiz storage keys', () => {
  it('builds and splits keys', () => {
    expect(qkey('stats.v1', 'new-one')).toBe('mahiear.q.new-one.stats.v1');
    expect(qkey('stats.v1', null)).toBe(`mahiear.q.${LEGACY_QUIZ}.stats.v1`);
    for (const name of QUIZ_KEYS) expect(splitQuizKey(qkey(name, 'x-1'))).toEqual({ code: 'x-1', name });
    for (const bad of [
      'mahiear.q.',
      'mahiear.q.stats.v1',
      'mahiear.q.x.unknown.v1',
      'mahiear.q.X.stats.v1',
      'mahiear.q.prep.stats.v1',
      'mahiear.q..stats.v1',
      'mahiear.stats.v1',
      'other.q.x.stats.v1',
      'mahiear.q.x.stats.v1.extra',
    ])
      expect(splitQuizKey(bad), bad).toBeNull();
  });

  it('maps only the old per-quiz keys to the old quiz', () => {
    expect(legacyTarget('mahiear.stats.v1')).toBe(`mahiear.q.${LEGACY_QUIZ}.stats.v1`);
    expect(legacyTarget('mahiear.run.random.v1')).toBe(`mahiear.q.${LEGACY_QUIZ}.run.random.v1`);
    expect(legacyTarget('mahiear.manifest.v1')).toBe(`mahiear.q.${LEGACY_QUIZ}.manifest.v1`);
    for (const global of ['mahiear.settings.v2', 'mahiear.playlist.v1', 'mahiear.queue.v1', 'mahiear.screen.v1', 'x.stats.v1'])
      expect(legacyTarget(global), global).toBeNull();
    expect(legacyTarget(`mahiear.q.${LEGACY_QUIZ}.stats.v1`)).toBeNull();
  });
});

describe('moving the single-quiz data into the old quiz', () => {
  it('moves progress and keeps global keys', () => {
    const s = new MemoryStorage();
    s.setItem('mahiear.stats.v1', '{"v":1}');
    s.setItem('mahiear.run.full.v1', '"run"');
    s.setItem('mahiear.selection.v1', '[]');
    s.setItem('mahiear.settings.v2', '{}');
    s.setItem('mahiear.queue.v1', '[]');
    s.setItem('unrelated', 'x');
    expect(migrateLegacyKeys(s)).toBe(3);
    expect(s.getItem(`mahiear.q.${LEGACY_QUIZ}.stats.v1`)).toBe('{"v":1}');
    expect(s.getItem(`mahiear.q.${LEGACY_QUIZ}.run.full.v1`)).toBe('"run"');
    expect(s.getItem('mahiear.stats.v1')).toBeNull();
    expect(s.getItem('mahiear.settings.v2')).toBe('{}');
    expect(s.getItem('mahiear.queue.v1')).toBe('[]');
    expect(s.getItem('unrelated')).toBe('x');
  });

  it('is idempotent and never overwrites newer data', () => {
    const s = new MemoryStorage();
    s.setItem(`mahiear.q.${LEGACY_QUIZ}.stats.v1`, 'new');
    s.setItem('mahiear.stats.v1', 'old');
    expect(migrateLegacyKeys(s)).toBe(0);
    expect(s.getItem(`mahiear.q.${LEGACY_QUIZ}.stats.v1`)).toBe('new');
    expect(s.getItem('mahiear.stats.v1')).toBeNull();
    expect(migrateLegacyKeys(s)).toBe(0);
    expect(migrateLegacyKeys(new MemoryStorage())).toBe(0);
  });

  it('stops without losing the old copy when storage is full', () => {
    const s = new MemoryStorage();
    s.setItem('mahiear.stats.v1', 'old');
    s.failOn = `mahiear.q.${LEGACY_QUIZ}.stats.v1`;
    expect(migrateLegacyKeys(s)).toBe(0);
    expect(s.getItem('mahiear.stats.v1')).toBe('old');
  });
});

describe('quiz metadata from the server', () => {
  it('parses quiz info and the quiz list', () => {
    expect(parseQuizMeta({ code: 'x', title: 'Икс', finished: true })).toEqual({ code: 'x', title: 'Икс', finished: true, restricted: false });
    expect(parseQuizMeta({ code: 'x', title: 'Икс' })).toEqual({ code: 'x', title: 'Икс', finished: false, restricted: false });
    expect(parseQuizMeta({ code: 'x', title: 'Икс', restricted: true })?.restricted).toBe(true);
    expect(parseQuizMeta({ code: 'x', title: 'Икс', restricted: 'yes' })?.restricted).toBe(false);
    expect(parseQuizMeta({ code: 'x', title: 'Икс', finished: 'yes' })?.finished).toBe(false);
    for (const bad of [null, 1, 'x', {}, { code: 'x' }, { code: 'prep', title: 't' }, { code: 'X', title: 't' }, { code: 'x', title: '' }, { code: 'x', title: 't'.repeat(201) }])
      expect(parseQuizMeta(bad)).toBeNull();

    const list = {
      quizzes: [
        { code: 'a1', title: 'A', finished: false, restricted: true, tracks: 40, works: 12 },
        { code: 'b', title: 'B', finished: true, restricted: false, tracks: 0, works: 0 },
      ],
    };
    expect(parseQuizList(list)).toEqual(list.quizzes);
    expect(parseQuizList({ quizzes: [] })).toEqual([]);
    for (const bad of [
      null,
      [],
      { quizzes: 'x' },
      { quizzes: [{ code: 'a1', title: 'A', tracks: -1, works: 0 }] },
      { quizzes: [{ code: 'a1', title: 'A', tracks: 1.5, works: 0 }] },
      { quizzes: [{ code: 'a1', title: 'A', works: 0 }] },
      { quizzes: [list.quizzes[0], list.quizzes[0]] },
      { quizzes: Array.from({ length: 501 }, (_, i) => ({ code: `q${i}`, title: 't', tracks: 0, works: 0 })) },
    ])
      expect(parseQuizList(bad)).toBeNull();
  });

  it('reads cached manifests with and without quiz info', () => {
    expect(parseStored({ ...manifest, quiz: { code: 'x', title: 'Икс' } }, 'x')?.meta?.title).toBe('Икс');
    expect(parseStored(manifest, 'x')).toEqual({ manifest, meta: null });
    expect(parseStored({ ...manifest, quiz: { code: 'other', title: 'O' } }, 'x')?.meta).toBeNull();
    expect(parseStored({ ...manifest, quiz: 'broken' }, 'x')?.meta).toBeNull();
    expect(parseStored({ ...manifest, tracks: 'x' }, 'x')).toBeNull();
    expect(parseStored(null, 'x')).toBeNull();
  });
});

describe('progress is kept per quiz', () => {
  it('stats and runs of one quiz never show up in another', async () => {
    const { quiz } = await import('../lib/quizzes');
    const st = await import('../lib/stats');
    const runs = await import('../lib/runs');
    quiz.value = 'one';
    st.initStats();
    st.recordAnswer(id(1), undefined, 'didnt');
    st.recordCompletedRun();
    runs.dropRun('full');
    quiz.value = 'two';
    expect(st.initStats()).toBe('ok');
    expect(st.stats.value.completedRuns).toBe(0);
    expect(st.stats.value.tracks).toEqual({});
    expect(runs.loadRun('full').status).toBe('missing');
    quiz.value = 'one';
    st.initStats();
    expect(st.stats.value.completedRuns).toBe(1);
    expect(st.stats.value.tracks[id(1)]?.didnt).toBe(1);

    st.resetStats();
    quiz.value = 'two';
    st.recordCompletedRun();
    st.resetStats();
    for (const code of ['one', 'two']) {
      quiz.value = code;
      st.initStats();
      expect(st.stats.value.completedRuns, code).toBe(0);
    }
    quiz.value = null;
  });
});
