import { afterEach, describe, expect, it, vi } from 'vitest';
import type { LibraryItem } from '../api';
import { LIB_REF } from '../identity';
import { oldestFirst, orderLine, playlistOrder, type Kept } from './playlist-order';

/** What was kept of a playlist that had `ids` when Stash first looked. */
const seen = (...ids: string[]): Kept => ({ ids, before: ids.length });

describe('playlist addition order', () => {
	it('starts with the saved order for a playlist not seen before, and knows no dates', () => {
		expect(oldestFirst(['c', 'a', 'b'], null)).toEqual({ order: [0, 1, 2], before: 3 });
	});
	it('maps sorted rows back to real positions after moves, removals and additions', () => {
		const songs = ['d', 'c', 'a'];
		const { order, before } = oldestFirst(songs, seen('a', 'b', 'c'));
		expect(order).toEqual([2, 1, 0]);
		expect(before).toBe(2);
		expect(order.reverse().map((i) => songs[i])).toEqual(['d', 'c', 'a']);
	});
	it('treats a song added back later as new', () => {
		const songs = ['c', 'b'];
		const kept = oldestFirst(songs, seen('a', 'b', 'c'));
		const next = { ids: kept.order.map((i) => songs[i]), before: kept.before };
		expect(oldestFirst(['c', 'b', 'a'], next)).toEqual({ order: [1, 0, 2], before: 2 });
	});
	it('keeps every occurrence when an import repeats a song', () => {
		expect(oldestFirst(['b', 'a', 'a'], seen('a', 'b', 'a'))).toEqual({ order: [1, 0, 2], before: 3 });
	});
	it('knows all of a playlist that was empty when Stash first looked', () => {
		expect(oldestFirst(['a', 'b'], seen())).toEqual({ order: [0, 1], before: 0 });
	});
});

describe('the order kept in the window', () => {
	afterEach(() => vi.unstubAllGlobals());
	const songs = (...ids: string[]) => ids.map((id) => ({ key: `k${id}`, refs: { [LIB_REF]: id } }) as unknown as LibraryItem);
	function store() {
		const kept = new Map<string, string>();
		vi.stubGlobal('localStorage', { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v) });
		return kept;
	}

	it('remembers what it saw of each playlist by itself, and a look at it saves nothing', () => {
		const kept = store();
		playlistOrder('1.100', songs('1', '2', '3'), true);
		// Song 3 moved to the top by hand, then song 4 added: 3 is still older than 4.
		expect(playlistOrder('1.100', songs('3', '1', '2', '4'))).toEqual({ order: [1, 2, 0, 3], before: 3 });
		expect(kept.get('stash.playlist.order.1.100')).toBe('{"ids":["1","2","3"],"before":3}');
		expect(playlistOrder('2.100', songs('3', '1'))).toEqual({ order: [0, 1], before: 2 });
	});

	it('still knows, the next time, which songs were there from the start', () => {
		store();
		playlistOrder('1.100', songs('1', '2'), true);
		playlistOrder('1.100', songs('1', '2', '3'), true);
		playlistOrder('1.100', songs('2', '3', '4'), true);
		expect(playlistOrder('1.100', songs('2', '3', '4'))).toEqual({ order: [0, 1, 2], before: 1 });
	});

	it('starts again from the playlist’s own order when what was kept can’t be read, or there is no store', () => {
		const kept = store();
		for (const bad of ['["3","1"]', 'null', '{"ids":7}', 'x']) {
			kept.set('stash.playlist.order.1.100', bad);
			expect(playlistOrder('1.100', songs('3', '1'))).toEqual({ order: [0, 1], before: 2 });
		}
		vi.stubGlobal('localStorage', undefined);
		expect(playlistOrder('1.100', songs('3', '1'), true)).toEqual({ order: [0, 1], before: 2 });
	});
});

describe('what a sorted playlist says about songs with no known date', () => {
	it('says so when it knows none', () => {
		expect(orderLine('recent', 60, 60)).toBe('Stash can’t tell when these songs were added. They’re in the order it first saw them, last one first. Songs added from now on go on top.');
		expect(orderLine('oldest', 60, 60)).toBe('Stash can’t tell when these songs were added. They’re in the order it first saw them. Songs added from now on go at the end.');
	});
	it('says how many, and where they are, when it knows some', () => {
		expect(orderLine('recent', 1997, 2000)).toBe('Stash can’t tell when 1,997 of these songs were added. They come after the others, in the order it first saw them, last one first.');
		expect(orderLine('oldest', 2, 5)).toBe('Stash can’t tell when 2 of these songs were added. They come first, in the order it first saw them.');
		expect(orderLine('recent', 1, 5)).toBe('Stash can’t tell when one of these songs was added. It comes after the others.');
	});
	it('says nothing once it knows them all', () => {
		expect(orderLine('recent', 0, 5)).toBeNull();
	});
});
