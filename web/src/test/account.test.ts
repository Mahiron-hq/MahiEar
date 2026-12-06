import { describe, expect, it } from 'vitest';
import { hasAccess, parseAccount, parsePending } from '../lib/account';

describe('account from the server', () => {
  it('parses a signed-in visitor', () => {
    const a = parseAccount({
      login: true,
      user: { name: 'Анна', username: 'anna_p' },
      access: { q1: 'granted', q2: 'pending', q3: 'denied', q4: 'vip', q5: 1 },
      sessions: [
        { id: 1, device: 'Chrome, Android', seen: 100, current: true },
        { id: 'x', device: 'bad', seen: 1 },
        { id: 2, device: 'Safari, iPhone', seen: 50 },
      ],
    });
    expect(a).toEqual({
      login: true,
      user: { name: 'Анна', username: 'anna_p' },
      access: { q1: 'granted', q2: 'pending', q3: 'denied' },
      sessions: [
        { id: 1, device: 'Chrome, Android', seen: 100, current: true },
        { id: 2, device: 'Safari, iPhone', seen: 50, current: false },
      ],
    });
    expect(hasAccess('q1', a)).toBe(true);
    expect(hasAccess('q2', a)).toBe(false);
    expect(hasAccess(null, a)).toBe(false);
  });

  it('ignores access without a user and rejects junk', () => {
    const a = parseAccount({ login: false, user: null, access: { q1: 'granted' }, sessions: [{ id: 1, device: 'x', seen: 1 }] });
    expect(a).toEqual({ login: false, user: null, access: {}, sessions: [] });
    expect(hasAccess('q1', a)).toBe(false);
    expect(parseAccount(null)).toBeNull();
    expect(parseAccount('x')).toBeNull();
    expect(parseAccount({ user: { name: '' } })?.user).toBeNull();
  });
});

describe('login started before a reload', () => {
  const now = 1_000_000_000;
  const url = 'https://t.me/MahiEar_access_bot?start=login_ABCD2345';

  it('is resumed while it can still be confirmed', () => {
    expect(parsePending({ url, code: 'ABCD-2345', started: now - 60_000 }, now)).toEqual({ url, code: 'ABCD-2345', started: now - 60_000 });
    expect(parsePending({ url, code: '<b>', started: now }, now)).toEqual({ url, code: null, started: now });
  });

  it('is dropped when old, foreign or broken', () => {
    expect(parsePending({ url, code: null, started: now - 5 * 60_000 - 1 }, now)).toBeNull();
    expect(parsePending({ url, code: null, started: now + 1 }, now)).toBeNull();
    expect(parsePending({ url: 'https://example.com/x', code: null, started: now }, now)).toBeNull();
    expect(parsePending({ url, started: 'x' }, now)).toBeNull();
    expect(parsePending(null, now)).toBeNull();
  });
});
