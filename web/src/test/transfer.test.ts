import { describe, expect, it } from 'vitest';
import { DEFAULTS } from '../lib/settings';
import { collect, parseImport, replaceAll } from '../lib/transfer';

const file = (data: Record<string, unknown>, extra: Record<string, unknown> = {}) =>
  JSON.stringify({ app: 'MahiEar', format: 2, exported: '2026-12-06T00:00:00Z', data, ...extra });
const oldFile = (data: Record<string, unknown>) => file(data, { format: 1 });
const OLD = 'mahiear.q.weber-schubert';
const NEW = 'mahiear.q.new-one';
const stats = { v: 1, completedRuns: 3, listens: 9, tracks: {} };

class MemoryStorage {
  map = new Map<string, string>();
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
    this.map.set(k, v);
  }
  removeItem(k: string) {
    this.map.delete(k);
  }
  clear() {
    this.map.clear();
  }
}

describe('progress transfer', () => {
  it('reads files of the single-quiz site into the old quiz', () => {
    const r = parseImport(
      oldFile({
        'mahiear.settings.v2': DEFAULTS,
        'mahiear.stats.v1': { v: 1, completedRuns: 3, listens: 9, tracks: {} },
        'mahiear.queue.v1': [],
        'mahiear.stats.v2': {},
        'other.key': 1,
        'mahiear.selection.v1': 'broken',
      }),
    );
    expect(r.ok).toBe(true);
    if (r.ok) expect(Object.keys(r.data).sort()).toEqual([`${OLD}.stats.v1`, 'mahiear.settings.v2']);
  });

  it('keeps only known and valid keys of every quiz', () => {
    const r = parseImport(
      file({
        'mahiear.settings.v2': DEFAULTS,
        [`${OLD}.stats.v1`]: stats,
        [`${NEW}.stats.v1`]: stats,
        [`${NEW}.selection.v1`]: ['a'],
        [`${NEW}.manifest.v1`]: {},
        [`${NEW}.stats.v2`]: stats,
        [`${NEW}.run.full.v1`]: { broken: true },
        'mahiear.q.PREP.stats.v1': stats,
        'mahiear.q.prep.stats.v1': stats,
        'mahiear.stats.v1': stats,
        'mahiear.quizzes.v1': { quizzes: [] },
        'mahiear.queue.v1': [],
        __proto__: stats,
        constructor: stats,
      }),
    );
    expect(r.ok).toBe(true);
    if (r.ok)
      expect(Object.keys(r.data).sort()).toEqual([
        `${NEW}.selection.v1`,
        `${NEW}.stats.v1`,
        `${OLD}.stats.v1`,
        'mahiear.settings.v2',
      ]);
  });

  it('a run is accepted only under its own kind', () => {
    const run = {
      v: 1, id: 'r', kind: 'random', label: 'x', set: 's', sig: 'g', order: ['a'], pos: 0, revealed: [false],
      answers: {}, skipped: [], finished: false, counted: false,
    };
    const r = parseImport(file({ [`${NEW}.run.full.v1`]: run, [`${NEW}.run.random.v1`]: run }));
    expect(r.ok && Object.keys(r.data)).toEqual([`${NEW}.run.random.v1`]);
  });

  it('export, wipe and import give the same progress back', () => {
    const s = new MemoryStorage();
    s.setItem('mahiear.settings.v2', JSON.stringify(DEFAULTS));
    s.setItem(`${NEW}.stats.v1`, JSON.stringify(stats));
    s.setItem(`${NEW}.manifest.v1`, '{}');
    s.setItem('mahiear.queue.v1', '[]');
    s.setItem('mahiear.quizzes.v1', '{}');
    s.setItem('foreign', '1');
    s.setItem(`${OLD}.selection.v1`, 'not json');
    const exported = collect(s as unknown as Storage);
    expect(exported.format).toBe(2);
    expect(Object.keys(exported.data).sort()).toEqual([`${NEW}.stats.v1`, 'mahiear.settings.v2']);

    s.setItem(`${OLD}.stats.v1`, JSON.stringify({ ...stats, completedRuns: 99 }));
    const parsed = parseImport(JSON.stringify(exported));
    expect(parsed.ok).toBe(true);
    if (parsed.ok) replaceAll(s as unknown as Storage, parsed.data);
    expect(s.getItem(`${OLD}.stats.v1`)).toBeNull();
    expect(JSON.parse(s.getItem(`${NEW}.stats.v1`)!)).toEqual(stats);
    expect(s.getItem(`${NEW}.manifest.v1`)).toBe('{}');
    expect(s.getItem('mahiear.queue.v1')).toBe('[]');
    expect(s.getItem('foreign')).toBe('1');
  });

  it('rejects foreign or empty files', () => {
    expect(parseImport('not json').ok).toBe(false);
    expect(parseImport(JSON.stringify({ app: 'Other', format: 1, data: {} })).ok).toBe(false);
    expect(parseImport(file({ 'mahiear.settings.v2': DEFAULTS }, { format: 3 })).ok).toBe(false);
    expect(parseImport(file({ 'mahiear.settings.v2': DEFAULTS }, { format: '2' })).ok).toBe(false);
    expect(parseImport(file({ 'mahiear.settings.v2': DEFAULTS }, { app: 'mahiear' })).ok).toBe(false);
    expect(parseImport(JSON.stringify({ app: 'MahiEar', format: 2, data: [] })).ok).toBe(false);
    expect(parseImport('null').ok).toBe(false);
    expect(parseImport(file({ x: 'y'.repeat(1_000_001) })).ok).toBe(false);
    expect(parseImport(file({})).ok).toBe(false);
    expect(parseImport(file({ 'other.key': 1 })).ok).toBe(false);
  });
});
