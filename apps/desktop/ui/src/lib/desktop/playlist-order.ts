import type { LibraryItem, Playlist } from '../api';
import { LIB_REF } from '../identity';

export const playlistKey = (p: Playlist) => `${p.id}.${p.createdAt}`;

/** What the window keeps of a playlist: its songs by when they were added, oldest first, and how many of them, at the start, were
 * in it when Stash first looked (`before`). Nothing says when those were added. */
export type Kept = { ids: string[]; before: number };
/** The places of a playlist's songs, oldest first; the first `before` of them have no known date. */
export type Added = { order: number[]; before: number };

/** The core appends songs, but a manual move changes their positions. Keep the order we first saw them in,
 * dropping removed songs. For lists that predate this window's record (`kept` null), the saved positions are our only hint. */
export function oldestFirst(ids: string[], kept: Kept | null): Added {
	if (!kept) return { order: ids.map((_, i) => i), before: ids.length };
	const positions = new Map<string, number[]>();
	for (let i = ids.length - 1; i >= 0; i--) {
		const places = positions.get(ids[i]) ?? [];
		places.push(i);
		positions.set(ids[i], places);
	}
	const order: number[] = [];
	const seen = new Set<number>();
	let before = 0;
	kept.ids.forEach((id, k) => {
		const i = positions.get(id)?.pop();
		if (i === undefined) return;
		order.push(i);
		seen.add(i);
		if (k < kept.before) before++;
	});
	for (let i = 0; i < ids.length; i++) if (!seen.has(i)) order.push(i);
	return { order, before };
}

function read(saved: string | null): Kept | null {
	const v = JSON.parse(saved ?? 'null') as Partial<Kept> | null;
	return v && Array.isArray(v.ids) && typeof v.before === 'number' ? { ids: v.ids, before: v.before } : null;
}

/** The order of a playlist's songs by when they were added, oldest first, for the playlist `list` names (`playlistKey`).
 * Store only local track IDs, never song metadata. A missing or full store must not prevent library loading. */
export function playlistOrder(list: string, songs: LibraryItem[], save = false): Added {
	const ids = songs.map((item) => item.refs?.[LIB_REF] ?? item.key);
	const key = `stash.playlist.order.${list}`;
	let added: Added | undefined;
	try {
		const saved = localStorage.getItem(key);
		added = oldestFirst(ids, read(saved));
		if (save) {
			const next = JSON.stringify({ ids: added.order.map((i) => ids[i]), before: added.before });
			if (next !== saved) localStorage.setItem(key, next);
		}
	} catch {
		// Use the playlist order if storage is unavailable.
	}
	return added ?? oldestFirst(ids, null);
}

/** What a sorted playlist says when Stash can't tell when some of its songs were added; null when it knows of all. Without it,
 * "Recently added" would promise dates nobody has. */
export function orderLine(sort: 'recent' | 'oldest', before: number, all: number): string | null {
	if (before === 0) return null;
	const recent = sort === 'recent';
	if (before === all) return `Stash can’t tell when these songs were added. They’re in the order it first saw them${recent ? ', last one first' : ''}. Songs added from now on go ${recent ? 'on top' : 'at the end'}.`;
	const where = recent ? 'after the others' : 'first';
	if (before === 1) return `Stash can’t tell when one of these songs was added. It comes ${where}.`;
	return `Stash can’t tell when ${before.toLocaleString('en-US')} of these songs were added. They come ${where}, in the order it first saw them${recent ? ', last one first' : ''}.`;
}
