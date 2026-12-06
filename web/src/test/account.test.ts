import { describe, expect, it } from 'vitest';
import { hasAccess, parseAccount } from '../lib/account';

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
