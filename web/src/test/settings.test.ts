import { describe, expect, it } from 'vitest';
import { DEFAULTS, migrateSettingsV1, parseSettings, sanitize } from '../lib/settings';

describe('settings', () => {
  it('rejects invalid stored values', () => {
    expect(parseSettings(DEFAULTS)).toEqual(DEFAULTS);
    expect(parseSettings({ ...DEFAULTS, revealDelay: 16 })).toBeNull();
    expect(parseSettings({ ...DEFAULTS, revealDelay: 2.5 })).toBeNull();
    expect(parseSettings({ ...DEFAULTS, advanceAfter: 2 })).toBeNull();
    expect(parseSettings({ ...DEFAULTS, advanceAfter: 31 })).toBeNull();
    expect(parseSettings({ ...DEFAULTS, autoAdvance: 'sometimes' })).toBeNull();
    expect(parseSettings('garbage')).toBeNull();
  });

  it('moves the old N from excerpt start to the reveal', () => {
    const old = { ...DEFAULTS, autoAdvance: 'after', revealDelay: 8, advanceAfter: 20 };
    expect(migrateSettingsV1(old)).toEqual({ ...DEFAULTS, autoAdvance: 'after', revealDelay: 8, advanceAfter: 12 });
    expect(migrateSettingsV1({ ...old, advanceAfter: 12 })?.advanceAfter).toBe(4);
    expect(migrateSettingsV1({ ...old, advanceAfter: 300 })?.advanceAfter).toBe(30);
    expect(migrateSettingsV1({ ...old, advanceAfter: 'x' })).toBeNull();
  });

  it('clamps updates into range', () => {
    expect(sanitize({ ...DEFAULTS, advanceAfter: 99, revealDelay: -3 })).toEqual({ ...DEFAULTS, advanceAfter: 30, revealDelay: 0 });
  });
});
