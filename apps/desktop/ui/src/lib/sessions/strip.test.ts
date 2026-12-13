import { describe, expect, it } from 'vitest';
import type { FollowedStation, Live, LiveSession, StationSummary } from './rules';
import { hereText, playingText, stripCards } from './strip';

const station = (id: string): StationSummary => ({ id, name: `Station ${id}`, hostName: null, vibe: null, up: 0, down: 0, followers: 0 });
const live = (n = 1): Live => ({ room: 'abc', track: null, listeners: n, paused: false, full: false });
const session = (id: string, n = 1): LiveSession => ({ ...live(n), station: station(id), crowd: [], startedAt: 1 });
const followed = (id: string, on: boolean): FollowedStation => ({ ...station(id), ...(on ? { live: live(3) } : {}) });

describe('the live strip', () => {
	it('is empty with nothing live, or before the directory has loaded', () => {
		expect(stripCards(null, null)).toEqual([]);
		expect(stripCards([followed('a', false)], [])).toEqual([]);
	});
	it('puts followed stations that are live first, then the rest in the service order', () => {
		const cards = stripCards([followed('f1', true), followed('off', false)], [session('x'), session('f1'), session('y')]);
		expect(cards.map((c) => c.station.id)).toEqual(['f1', 'x', 'y']);
		expect(cards[0]!.live.listeners).toBe(3);
	});
	it('shows a station once', () => {
		expect(stripCards([followed('a', true), followed('a', true)], [session('a')])).toHaveLength(1);
	});
	it('holds at most `max` live cards', () => {
		const many = Array.from({ length: 30 }, (_, i) => session(`s${i}`));
		expect(stripCards(null, many)).toHaveLength(12);
		expect(stripCards(null, many, 3)).toHaveLength(3);
	});
});

describe('what a live card says', () => {
	it('counts who is here', () => {
		expect(hereText(1)).toBe('1 here');
		expect(hereText(12)).toBe('12 here');
	});
	it('says what is playing, paused, or starting', () => {
		const track = { t: 'Reckoner', a: 'Radiohead' } as Live['track'];
		expect(playingText({ paused: false, track })).toBe('Reckoner · Radiohead');
		expect(playingText({ paused: true, track })).toBe('Paused');
		expect(playingText({ paused: false, track: null })).toBe('Starting');
	});
});
