import { describe, expect, it } from 'vitest';
import { DEFAULTS } from '../lib/settings';
import { parseImport } from '../lib/transfer';

const file = (data: Record<string, unknown>, extra: Record<string, unknown> = {}) =>
  JSON.stringify({ app: 'MahiEar', format: 1, exported: '2026-12-06T00:00:00Z', data, ...extra });

describe('progress transfer', () => {
  it('keeps only known and valid keys', () => {
    const r = parseImport(
      file({
        'mahiear.settings.v2': DEFAULTS,
        'mahiear.stats.v1': { v: 1, completedRuns: 3, listens: 9, tracks: {} },
        'mahiear.queue.v1': [],
        'mahiear.stats.v2': {},
        'other.key': 1,
        'mahiear.selection.v1': 'broken',
      }),
    );
    expect(r.ok).toBe(true);
    if (r.ok) expect(Object.keys(r.data).sort()).toEqual(['mahiear.settings.v2', 'mahiear.stats.v1']);
  });

  it('rejects foreign or empty files', () => {
    expect(parseImport('not json').ok).toBe(false);
    expect(parseImport(JSON.stringify({ app: 'Other', format: 1, data: {} })).ok).toBe(false);
    expect(parseImport(file({}, { format: 2 })).ok).toBe(false);
    expect(parseImport(file({ 'other.key': 1 })).ok).toBe(false);
  });
});
