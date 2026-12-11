import { describe, expect, it } from 'vitest';
import { LEGACY_SUPPORTERS, TICKER_ANNOUNCEMENTS, checkSupporters, loadSupporters, passSeconds, tickerSegments, withLegacy, type Supporter } from './ticker';

const s = (name: string, amountUsd = 5, message = ''): Supporter => ({ name, amountUsd, message });

describe('tickerSegments', () => {
	it('weaves an announcement after every third supporter and ends with the unused ones', () => {
		const out = tickerSegments([s('a'), s('b'), s('c'), s('d')]);
		expect(out.map((x) => x.kind)).toEqual(['shout', 'shout', 'shout', 'note', 'shout', 'note']);
		expect(out[3]).toEqual({ kind: 'note', text: TICKER_ANNOUNCEMENTS[0] });
		expect(out[5]).toEqual({ kind: 'note', text: TICKER_ANNOUNCEMENTS[1] });
	});
	it('with no supporters still carries every announcement', () => {
		expect(tickerSegments([]).map((x) => (x.kind === 'note' ? x.text : ''))).toEqual(TICKER_ANNOUNCEMENTS);
	});
	it('writes the amount in dollars', () => {
		expect(tickerSegments([s('a', 10, 'hi')])[0]).toEqual({ kind: 'shout', name: 'a', amount: '$10', message: 'hi' });
	});
});

describe('withLegacy', () => {
	it('adds the legacy donors after the live ones, skipping a name already live', () => {
		const out = withLegacy([s('cedric')]);
		expect(out[0]!.name).toBe('cedric');
		expect(out.map((x) => x.name)).toEqual(['cedric', ...LEGACY_SUPPORTERS.slice(1).map((x) => x.name)]);
	});
});

describe('announcements', () => {
	it('names Bandcamp and has no call for developers', () => {
		const all = TICKER_ANNOUNCEMENTS.join(' ');
		expect(all).toContain('Bandcamp');
		expect(all).not.toMatch(/developers wanted|PRs/i);
	});
});

describe('passSeconds', () => {
	it('runs at 31 px a second, never faster than 20 s a pass', () => {
		expect(passSeconds(3100)).toBe(100);
		expect(passSeconds(100)).toBe(20);
	});
});

describe('checkSupporters', () => {
	it('cleans the answer as the web does', () => {
		expect(checkSupporters({ supporters: [{ name: ' Robin ', amountUsd: 5, message: ' hi ' }, { name: '', amountUsd: 3 }, { name: 'Sam', amountUsd: -2.5 }, null] })).toEqual([
			{ name: 'Robin', amountUsd: 5, message: 'hi' },
			{ name: 'Sam', amountUsd: 0, message: '' }
		]);
	});
	it('is null when it is not a list', () => {
		expect(checkSupporters(null)).toBeNull();
		expect(checkSupporters({ supporters: 'x' })).toBeNull();
	});
});

describe('loadSupporters', () => {
	it('gives the live list', async () => {
		expect(await loadSupporters(async () => ({ supporters: [{ name: 'Robin', amountUsd: 5, message: '' }] }))).toEqual([{ name: 'Robin', amountUsd: 5, message: '' }]);
	});
	it('is null on any failure, so only the early supporters show', async () => {
		expect(await loadSupporters(async () => Promise.reject(new Error('409 offline')))).toBeNull();
		expect(await loadSupporters(async () => ({ nope: 1 }))).toBeNull();
		expect(withLegacy((await loadSupporters(async () => { throw new Error('x'); })) ?? []).map((x) => x.name)).toEqual(LEGACY_SUPPORTERS.map((x) => x.name));
	});
});
