import { describe, expect, it } from 'vitest';
import { oldestFirst } from './playlist-order';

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
