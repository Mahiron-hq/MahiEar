export type AutoAdvance = 'off' | 'end' | 'after';

export interface Settings {
  revealDelay: number;
  autoAdvance: AutoAdvance;
  advanceAfter: number;
  normalize: boolean;
  background: boolean;
  offline: boolean;
  volume: number;
}

export const DELAY_MIN = 0;
export const DELAY_MAX = 15;
export const ADVANCE_MIN = 3;
export const ADVANCE_MAX = 30;

export const DEFAULTS: Settings = {
  revealDelay: 8,
  autoAdvance: 'off',
  advanceAfter: 8,
  normalize: true,
  background: true,
  offline: true,
  volume: 1,
};

export function clampInt(v: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, Math.round(v)));
}

function parseWith(raw: unknown, after: (v: unknown, delay: number) => number | null): Settings | null {
  if (!raw || typeof raw !== 'object') return null;
  const r = raw as Record<string, unknown>;
  const num = (v: unknown, min: number, max: number) =>
    typeof v === 'number' && Number.isInteger(v) && v >= min && v <= max ? v : null;
  const delay = num(r.revealDelay, DELAY_MIN, DELAY_MAX);
  const mode = r.autoAdvance === 'off' || r.autoAdvance === 'end' || r.autoAdvance === 'after' ? r.autoAdvance : null;
  const vol = typeof r.volume === 'number' && r.volume >= 0 && r.volume <= 1 ? r.volume : null;
  const bools = [r.normalize, r.background, r.offline];
  if (delay === null || mode === null || vol === null || bools.some((b) => typeof b !== 'boolean')) return null;
  const advance = after(r.advanceAfter, delay);
  if (advance === null) return null;
  return {
    revealDelay: delay,
    autoAdvance: mode,
    advanceAfter: advance,
    normalize: r.normalize as boolean,
    background: r.background as boolean,
    offline: r.offline as boolean,
    volume: vol,
  };
}

export function parseSettings(raw: unknown): Settings | null {
  return parseWith(raw, (v) =>
    typeof v === 'number' && Number.isInteger(v) && v >= ADVANCE_MIN && v <= ADVANCE_MAX ? v : null,
  );
}

// v1 counted N from the start of the excerpt, v2 counts it from the reveal
export function migrateSettingsV1(raw: unknown): Settings | null {
  return parseWith(raw, (v, delay) =>
    typeof v === 'number' && Number.isInteger(v) && v >= 0 && v <= 3600 ? clampInt(v - delay, ADVANCE_MIN, ADVANCE_MAX) : null,
  );
}

export function sanitize(s: Settings): Settings {
  return {
    ...s,
    revealDelay: clampInt(s.revealDelay, DELAY_MIN, DELAY_MAX),
    advanceAfter: clampInt(s.advanceAfter, ADVANCE_MIN, ADVANCE_MAX),
  };
}
