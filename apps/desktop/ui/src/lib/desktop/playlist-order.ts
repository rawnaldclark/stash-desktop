import type { LibraryItem, Playlist } from '../api';
import { LIB_REF } from '../identity';

export const playlistKey = (p: Playlist) => `${p.id}.${p.createdAt}`;

/** The core appends songs, but a manual move changes their positions. Keep the order we first saw them in,
 * dropping removed songs. For lists that predate this window's record, the saved positions are our only hint. */
export function oldestFirst(ids: string[], previous: string[]): number[] {
	const positions = new Map<string, number[]>();
	for (let i = ids.length - 1; i >= 0; i--) {
		const places = positions.get(ids[i]) ?? [];
		places.push(i);
		positions.set(ids[i], places);
	}
	const order: number[] = [];
	const seen = new Set<number>();
	for (const id of previous) {
		const i = positions.get(id)?.pop();
		if (i === undefined) continue;
		order.push(i);
		seen.add(i);
	}
	for (let i = 0; i < ids.length; i++) if (!seen.has(i)) order.push(i);
	return order;
}

/** The order of a playlist's songs by when they were added, oldest first, for the playlist `list` names (`playlistKey`).
 * Store only local track IDs, never song metadata. A missing or full store must not prevent library loading. */
export function playlistOrder(list: string, songs: LibraryItem[], save = false): number[] {
	const ids = songs.map((item) => item.refs?.[LIB_REF] ?? item.key);
	const key = `stash.playlist.order.${list}`;
	let order: number[] | undefined;
	try {
		const saved = localStorage.getItem(key);
		const previous: unknown = JSON.parse(saved ?? '[]');
		order = oldestFirst(ids, Array.isArray(previous) ? previous : []);
		if (save) {
			const next = JSON.stringify(order.map((i) => ids[i]));
			if (next !== saved) localStorage.setItem(key, next);
		}
	} catch {
		// Use the playlist order if storage is unavailable.
	}
	return order ?? ids.map((_, i) => i);
}
