import { describe, expect, it } from 'vitest';
import { ANNOUNCEMENT_EVERY, LEGACY_SUPPORTERS, TICKER_ANNOUNCEMENTS, checkAnnouncements, checkEvery, checkSupporters, loadSupporters, loadTicker, passSeconds, resolveAnnouncements, tickerSegments, today, withLegacy, type Supporter } from './ticker';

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

describe('remote announcements', () => {
	const a = (id: string, extra: object = {}) => ({ id, text: `text ${id}`, ...extra });
	const day = '2026-12-12';

	it('keeps the built-in lines and cadence when the core sent none', () => {
		expect(resolveAnnouncements(null, day)).toEqual({ texts: TICKER_ANNOUNCEMENTS, every: ANNOUNCEMENT_EVERY });
		expect(resolveAnnouncements({ announcements: null, every: null }, day).texts).toEqual(TICKER_ANNOUNCEMENTS);
	});
	it('replaces them with the remote list, in order, with its cadence; an empty list is no announcements', () => {
		expect(resolveAnnouncements({ announcements: [a('b'), a('a')], every: 5 }, day)).toEqual({ texts: ['text b', 'text a'], every: 5 });
		expect(resolveAnnouncements({ announcements: [], every: null }, day).texts).toEqual([]);
		expect(tickerSegments([s('a')], [], 3).map((x) => x.kind)).toEqual(['shout']);
	});
	it('filters by the device date (inclusive) and by app', () => {
		const list = [a('future', { from: '2026-12-13' }), a('from', { from: day }), a('until', { until: day }), a('past', { until: '2026-12-11' }), a('web', { apps: ['web'] }), a('mine', { apps: ['desktop', 'android'] })];
		expect(resolveAnnouncements({ announcements: list, every: null }, day).texts).toEqual(['text from', 'text until', 'text mine']);
	});
	it('checks the core answer again: bad entries and fields out, null when not a list', () => {
		expect(checkAnnouncements({ supporters: [] })).toBeNull();
		expect(checkAnnouncements({ announcements: 'x' })).toBeNull();
		expect(checkAnnouncements({ announcements: [{ id: 'a', text: ' Hi ', from: 'soon', until: '2026-12-31', apps: ['web', 3] }, { id: 'b', text: ' ' }, null, { id: 'c' }] })).toEqual([{ id: 'a', text: 'Hi', until: '2026-12-31', apps: ['web'] }]);
		expect(checkAnnouncements({ announcements: [] })).toEqual([]);
	});
	it('takes a cadence only as a whole number from 1 to 50', () => {
		expect([checkEvery({ every: 4 }), checkEvery({ every: 0 }), checkEvery({ every: 51 }), checkEvery({ every: 2.5 }), checkEvery({ every: '3' }), checkEvery({})]).toEqual([4, null, null, null, null, null]);
	});
	it('loadTicker passes the supporters and the remote lines; any failure is null; loadSupporters is unchanged', async () => {
		const answer = { supporters: [{ name: 'Robin', amountUsd: 5, message: '' }], announcements: [a('x')], every: 2 };
		expect(await loadTicker(async () => answer)).toEqual({ supporters: [s('Robin')], announcements: [{ id: 'x', text: 'text x' }], every: 2 });
		expect(await loadTicker(async () => ({ supporters: [] }))).toEqual({ supporters: [], announcements: null, every: null });
		expect(await loadTicker(async () => Promise.reject(new Error('offline')))).toBeNull();
		expect(await loadTicker(async () => ({ nope: 1 }))).toBeNull();
		expect(await loadSupporters(async () => answer)).toEqual([s('Robin')]);
	});
	it('today is the device date as YYYY-MM-DD', () => {
		expect(today(new Date(2026, 0, 5))).toBe('2026-01-05');
	});
});
