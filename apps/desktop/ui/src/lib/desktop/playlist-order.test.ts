import { afterEach, describe, expect, it, vi } from 'vitest';
import type { LibraryItem } from '../api';
import { LIB_REF } from '../identity';
import { oldestFirst, playlistOrder } from './playlist-order';

describe('playlist addition order', () => {
	it('starts with the saved order for a playlist not seen before', () => {
		expect(oldestFirst(['c', 'a', 'b'], [])).toEqual([0, 1, 2]);
	});
	it('maps sorted rows back to real positions after moves, removals and additions', () => {
		const songs = ['d', 'c', 'a'];
		const order = oldestFirst(songs, ['a', 'b', 'c']);
		expect(order).toEqual([2, 1, 0]);
		expect(order.reverse().map((i) => songs[i])).toEqual(['d', 'c', 'a']);
	});
	it('treats a song added back later as new', () => {
		const kept = ['c', 'b'];
		const previous = oldestFirst(kept, ['a', 'b', 'c']).map((i) => kept[i]);
		expect(oldestFirst(['c', 'b', 'a'], previous)).toEqual([1, 0, 2]);
	});
	it('keeps every occurrence when an import repeats a song', () => {
		expect(oldestFirst(['b', 'a', 'a'], ['a', 'b', 'a'])).toEqual([1, 0, 2]);
	});
});

describe('the order kept in the window', () => {
	afterEach(() => vi.unstubAllGlobals());
	const songs = (...ids: string[]) => ids.map((id) => ({ key: `k${id}`, refs: { [LIB_REF]: id } }) as unknown as LibraryItem);

	it('remembers what it saw of each playlist by itself, and a look at it saves nothing', () => {
		const kept = new Map<string, string>();
		vi.stubGlobal('localStorage', { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v) });
		playlistOrder('1.100', songs('1', '2', '3'), true);
		// Song 3 moved to the top by hand, then song 4 added: 3 is still older than 4.
		expect(playlistOrder('1.100', songs('3', '1', '2', '4'))).toEqual([1, 2, 0, 3]);
		expect(kept.get('stash.playlist.order.1.100')).toBe('["1","2","3"]');
		expect(playlistOrder('2.100', songs('3', '1'))).toEqual([0, 1]);
	});

	it('falls back to the playlist’s own order without a store', () => {
		vi.stubGlobal('localStorage', undefined);
		expect(playlistOrder('1.100', songs('3', '1'), true)).toEqual([0, 1]);
	});
});
