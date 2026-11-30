import { describe, expect, it } from 'vitest';
import type { HistoryEntry, LibraryItem, Playlist } from '../api';
import { listenerCovers, tiles, wall } from './covers';

const item = (n: number, art = true) =>
	({ key: `k${n}`, title: `Song ${n}`, artist: 'A', album: `Album ${n % 5}`, refs: {}, addedAt: 0, artwork: art ? [{ url: `/api/art/${n % 5}` }] : undefined }) as unknown as LibraryItem;

describe('the listener’s covers', () => {
	it('come from the likes first, then the history, then the playlists, one per cover', () => {
		const likes = [item(1), item(6), item(2)];
		const history = [{ item: item(3), playedAt: 1 }, { item: item(11), playedAt: 2 }] as HistoryEntry[];
		const playlists = [{ items: [item(4), item(9, false)] }] as unknown as Playlist[];
		const covers = listenerCovers({ likes, history, playlists });
		// Songs 1 and 6 share Album 1's cover: it is there once.
		expect(covers.map((c) => c.artwork?.[0]?.url)).toEqual(['/api/art/1', '/api/art/2', '/api/art/3', '/api/art/4']);
		expect(listenerCovers({ likes, history, playlists }, 2)).toHaveLength(2);
	});

	it('fill a wall with placeholders when there are few, and never repeat before twelve', () => {
		const none = tiles([], 8);
		expect(none.every((t) => !t.artwork && t.seed)).toBe(true);
		expect(new Set(none.map((t) => t.seed)).size).toBe(8);
		const two = tiles(listenerCovers({ likes: [item(1), item(2)], history: [], playlists: [] }), 4);
		expect(two.slice(0, 2).every((t) => t.artwork)).toBe(true);
		expect(two.slice(2).every((t) => !t.artwork)).toBe(true);
		const w = wall([], 4, 5);
		expect(w).toHaveLength(4);
		expect(w.every((col) => col.length === 5)).toBe(true);
	});
});
