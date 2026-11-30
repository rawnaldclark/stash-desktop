/**
 * The listener's own covers, for the account screens (design D15: the wall, the ring of four, the picture tiles are made of
 * what they listen to; the web player's `account/covers.ts`). Taken from the library the window already holds (`L.likes`,
 * `L.history`, `L.playlists`): likes first, then recent plays, then playlists, one per cover. Nothing is fetched to find them:
 * the tiles are the library's own cover images, which the core serves.
 *
 * A new listener has few or none. The gaps are filled with the player's own placeholder tiles (ui/Cover.svelte draws one from
 * a seed), so a wall is always whole and never shows a broken image.
 */
import type { Artwork, HistoryEntry, LibraryItem, Playlist } from '../api';
import { pickArt } from '../ui/format';

/** One tile: a cover (`artwork`), or a placeholder coloured from `seed` when there is none. */
export type CoverTile = { artwork?: Artwork[]; seed: string };

/** Seeds of the placeholder tiles: each gives another colour, so a wall of them reads as a pattern, not as missing art. */
const SPARE = ['stash', 'sleeve', 'groove', 'needle', 'tape', 'radio', 'deck', 'vinyl', 'chorus', 'bridge', 'verse', 'encore', 'reverb', 'tempo', 'chord', 'echo'];

/** At least this many different tiles in a wall before it repeats (covers first, placeholders for the rest). */
const VARIETY = 12;

/**
 * The covers this library holds, most loved first, each once (two songs of one album share a cover). At most `max`.
 */
export function listenerCovers(lib: { likes: readonly LibraryItem[]; history: readonly HistoryEntry[]; playlists: readonly Playlist[] }, max = 60): CoverTile[] {
	const seen = new Set<string>();
	const out: CoverTile[] = [];
	const take = (item: LibraryItem | undefined) => {
		if (!item || out.length >= max) return;
		const url = pickArt(item.artwork, 200);
		if (!url || seen.has(url)) return;
		seen.add(url);
		out.push({ artwork: item.artwork, seed: item.album || item.title });
	};
	for (const item of lib.likes) take(item);
	for (const h of lib.history) take(h.item);
	for (const p of lib.playlists) for (const item of p.items) take(item);
	return out;
}

/**
 * `n` tiles for a wall or a group, starting `offset` tiles in: the listener's covers in order, with placeholders added until
 * there are enough different ones, then repeated to fill. With no covers at all it is a wall of placeholders.
 */
export function tiles(covers: readonly CoverTile[], n: number, offset = 0): CoverTile[] {
	const pool: CoverTile[] = [...covers];
	for (let i = 0; pool.length < Math.min(VARIETY, Math.max(n, 4)); i++) pool.push({ seed: SPARE[i % SPARE.length]! + (i >= SPARE.length ? String(i) : '') });
	return Array.from({ length: n }, (_, i) => pool[(offset + i) % pool.length]!);
}

/** A wall: `cols` columns of `rows` tiles, each column starting further into the covers so neighbours differ. */
export function wall(covers: readonly CoverTile[], cols: number, rows: number, offset = 0): CoverTile[][] {
	return Array.from({ length: cols }, (_, c) => tiles(covers, rows, offset + c * rows));
}
