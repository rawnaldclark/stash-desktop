/**
 * Pinned shortcuts on Home: the pure rules (what a pin is, how the list is kept, read back, changed, and how the quick grid at the
 * top of Home is filled). No storage and no window here (pins.svelte.ts keeps the list); everything is tested in pins.test.ts.
 *
 * A pin is a reference (a kind and an id), never a copy of a name or a cover: the grid looks the target up each time it is drawn,
 * so a renamed playlist shows its new name and one that is gone is simply not shown.
 */
import type { Artwork, HistoryEntry, LibraryItem } from '../api';
import { albumLink } from '../identity';

/** What can be pinned: the Liked songs, a playlist (a followed or YouTube Music mix is one too), one of Stash's own mixes
 *  (Daily Discover), an album (by the source it is read from, and its id there). */
export type PinRef = { kind: 'liked' } | { kind: 'playlist' | 'mix'; id: string } | { kind: 'album'; source: string; id: string };

/** Slots in the grid: four across, two down. */
export const GRID_SLOTS = 8;
/** The most pins kept (three rows of the grid): more would push Home's shelves off the screen. */
export const MAX_PINS = 12;
/** Where the list is kept (this window's localStorage, as the sidebar's open groups are). */
export const PINS_KEY = 'stash.homePins';
/** The sidebar's own pins (rows under Liked songs): a list of its own, kept the same way. */
export const SIDE_PINS_KEY = 'stash.sidePins';

/** A pin's identity: two pins of the same thing have the same key. */
export function pinKey(r: PinRef): string {
	switch (r.kind) {
		case 'liked':
			return 'liked';
		case 'album':
			return `album:${r.source}/${r.id}`;
		default:
			return `${r.kind}:${r.id}`;
	}
}

const text = (v: unknown, max = 300): v is string => typeof v === 'string' && v.length > 0 && v.length <= max;

/** One stored entry as a pin, or null when it is not one (a damaged or newer-version entry is skipped, never thrown on). */
function readOne(v: unknown): PinRef | null {
	if (typeof v !== 'object' || v === null) return null;
	const o = v as Record<string, unknown>;
	if (o.kind === 'liked') return { kind: 'liked' };
	if ((o.kind === 'playlist' || o.kind === 'mix') && text(o.id)) return { kind: o.kind, id: o.id };
	if (o.kind === 'album' && text(o.source) && text(o.id)) return { kind: 'album', source: o.source, id: o.id };
	return null;
}

/** What was stored, as pins in their order: anything unreadable is dropped, repeats are kept once, and the list is cut at MAX_PINS. */
export function parsePins(raw: string | null): PinRef[] {
	if (!raw) return [];
	let v: unknown;
	try {
		v = JSON.parse(raw);
	} catch {
		return [];
	}
	if (!Array.isArray(v)) return [];
	const seen = new Set<string>();
	const out: PinRef[] = [];
	for (const e of v) {
		const r = readOne(e);
		if (!r || seen.has(pinKey(r))) continue;
		seen.add(pinKey(r));
		out.push(r);
		if (out.length === MAX_PINS) break;
	}
	return out;
}

/** What is stored for the list. */
export const serializePins = (list: readonly PinRef[]): string => JSON.stringify(list);

export const isPinned = (list: readonly PinRef[], r: PinRef): boolean => list.some((p) => pinKey(p) === pinKey(r));

/** The list with `r` last (the order pinned in); unchanged when it is there already or the list is full. */
export function addPin(list: readonly PinRef[], r: PinRef): PinRef[] {
	if (isPinned(list, r) || list.length >= MAX_PINS) return [...list];
	return [...list, r];
}

export function removePin(list: readonly PinRef[], r: PinRef): PinRef[] {
	return list.filter((p) => pinKey(p) !== pinKey(r));
}

/** The pin at `from` moved to place `to` (both clamped to the list); the others keep their order. */
export function movePin(list: readonly PinRef[], from: number, to: number): PinRef[] {
	const out = [...list];
	if (from < 0 || from >= out.length) return out;
	const [p] = out.splice(from, 1);
	out.splice(Math.max(0, Math.min(to, out.length)), 0, p!);
	return out;
}

/** The pins that still have a target, in pin order: `find` answers the thing a pin points at, or undefined when there is none (any more). */
export function resolvePins<T>(list: readonly PinRef[], find: (r: PinRef) => T | undefined): { ref: PinRef; found: T }[] {
	const out: { ref: PinRef; found: T }[] = [];
	for (const ref of list) {
		const found = find(ref);
		if (found !== undefined) out.push({ ref, found });
	}
	return out;
}

/** A tile of the grid, before it is drawn: its key is its pin's key. */
export type Slot<T> = { key: string; ref: PinRef; found: T; pinned: boolean };

/**
 * The grid: the pins first, in order, then what was played lately (never a thing already there) until there are `max`
 * tiles. Pins are never cut to make room (the list is capped at MAX_PINS), so a long list shows all of them.
 */
export function fillSlots<T>(pinned: readonly { ref: PinRef; found: T }[], recent: readonly { ref: PinRef; found: T }[], max = GRID_SLOTS): Slot<T>[] {
	const out: Slot<T>[] = pinned.map((p) => ({ key: pinKey(p.ref), ref: p.ref, found: p.found, pinned: true }));
	const seen = new Set(out.map((s) => s.key));
	for (const r of recent) {
		if (out.length >= max) break;
		const key = pinKey(r.ref);
		if (seen.has(key)) continue;
		seen.add(key);
		out.push({ key, ref: r.ref, found: r.found, pinned: false });
	}
	return out;
}

/** What an album is, as far as the grid needs: its name and its cover. */
export type AlbumMeta = { title: string; artist: string; artwork?: Artwork[] };

/**
 * The albums played lately, newest first, each once: from the history's songs that know their album page. `fresh` filters the
 * plays (this computer's, not another device's).
 */
export function recentAlbums(history: readonly HistoryEntry[], fresh: (h: HistoryEntry) => boolean, max = GRID_SLOTS): { ref: PinRef; found: AlbumMeta }[] {
	const seen = new Set<string>();
	const out: { ref: PinRef; found: AlbumMeta }[] = [];
	for (const h of history) {
		if (!fresh(h)) continue;
		const i: LibraryItem = h.item;
		const link = albumLink(i);
		if (!i.album || !link) continue;
		const ref: PinRef = { kind: 'album', source: link.sourceId, id: link.id };
		const key = pinKey(ref);
		if (seen.has(key)) continue;
		seen.add(key);
		out.push({ ref, found: { title: i.album, artist: i.artist, ...(i.artwork?.length ? { artwork: i.artwork } : {}) } });
		if (out.length === max) break;
	}
	return out;
}
