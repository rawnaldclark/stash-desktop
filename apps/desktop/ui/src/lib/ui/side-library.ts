/**
 * The sidebar's library (Sidebar.svelte, SideLibrary.svelte): one list, as Spotify's. The pure rules: the choices kept on this
 * computer (a kind chip, a sort, a density), what each thing in the list is, when it was last played (this computer's history),
 * which things a chip and a search let through, their order, the folders that hold playlists, how wide the sidebar must be for
 * each look, and the arrow keys. No storage and no window here; everything is tested in side-library.test.ts.
 *
 * The order is always: Liked songs, then the pins (in the order pinned), then everything else as sorted.
 */
import type { HistoryEntry } from '../api';
import { albumLink, artistLink, fold } from '../identity';

// ---------------------------------------------------------------------------------------------------- the choices

/** A kind chip: one at a time, or none (everything). */
export type Chip = 'playlists' | 'mixes' | 'albums' | 'artists' | 'downloaded';
export const CHIPS: readonly { id: Chip; label: string }[] = [
	{ id: 'playlists', label: 'Playlists' },
	{ id: 'mixes', label: 'Mixes' },
	{ id: 'albums', label: 'Albums' },
	{ id: 'artists', label: 'Artists' },
	{ id: 'downloaded', label: 'Downloaded' }
];

/**
 * Recents: played lately on this computer (what is not in the history's reach comes after, newest added first). Recently added:
 * when it came into the library (followed, made, scanned). A–Z: by name. Most songs: the longest first.
 */
export type Sort = 'recents' | 'added' | 'az' | 'songs';
export const SORTS: readonly { id: Sort; label: string }[] = [
	{ id: 'recents', label: 'Recents' },
	{ id: 'added', label: 'Recently added' },
	{ id: 'az', label: 'A–Z' },
	{ id: 'songs', label: 'Most songs' }
];

/** Compact: names only. List: a cover, the name and a line under it. Grid: covers with names under them. */
export type Density = 'compact' | 'list' | 'grid';
export const DENSITIES: readonly { id: Density; label: string }[] = [
	{ id: 'compact', label: 'Compact' },
	{ id: 'list', label: 'List' },
	{ id: 'grid', label: 'Grid' }
];

export type Prefs = { chip: Chip | null; sort: Sort; density: Density };
export const PREFS_KEY = 'stash.sideLibrary';
export const DEFAULT_PREFS: Prefs = { chip: null, sort: 'recents', density: 'list' };

const isChip = (v: unknown): v is Chip => CHIPS.some((c) => c.id === v);
const isSort = (v: unknown): v is Sort => SORTS.some((s) => s.id === v);
const isDensity = (v: unknown): v is Density => DENSITIES.some((d) => d.id === v);

/** What was stored, as choices: anything unreadable is the default (never thrown on). */
export function parsePrefs(raw: string | null): Prefs {
	if (!raw) return { ...DEFAULT_PREFS };
	let v: unknown;
	try {
		v = JSON.parse(raw);
	} catch {
		return { ...DEFAULT_PREFS };
	}
	if (typeof v !== 'object' || v === null) return { ...DEFAULT_PREFS };
	const o = v as Record<string, unknown>;
	return {
		chip: isChip(o.chip) ? o.chip : null,
		sort: isSort(o.sort) ? o.sort : DEFAULT_PREFS.sort,
		density: isDensity(o.density) ? o.density : DEFAULT_PREFS.density
	};
}
export const serializePrefs = (p: Prefs): string => JSON.stringify({ chip: p.chip, sort: p.sort, density: p.density });

/** A chip pressed: on, or off when it was the one on. */
export const pressChip = (now: Chip | null, pressed: Chip): Chip | null => (now === pressed ? null : pressed);

// ---------------------------------------------------------------------------------------------------- widths

/** Under this many px the sidebar is narrow: the lines under names drop their kind, Create is a "+", the sort shows its icon only, and Grid is a list. */
export const NARROW = 220;
/** The grid's columns at a sidebar width: none (a list) when narrow, two, and three from 320 px. */
export const gridCols = (w: number): number => (w < NARROW ? 0 : w < 320 ? 2 : 3);
/** The density drawn: Grid falls back to List where the sidebar has no room for two columns. */
export const densityAt = (d: Density, w: number): Density => (d === 'grid' && gridCols(w) === 0 ? 'list' : d);

// ---------------------------------------------------------------------------------------------------- the things in the list

export type Kind = 'liked' | 'playlist' | 'mix' | 'album' | 'artist' | 'folder';

/**
 * One thing in the list. `key` is its identity, and for what can be pinned it is the pin's key (`playlist:12`, `mix:daily`,
 * `album:library/34`); an artist is `artist:library/5`, a folder `folder:3`. A time or a count that is not known is left out:
 * the sorts put the unknown after the known, never in between.
 */
export type Entry<T = unknown> = {
	key: string;
	kind: Kind;
	name: string;
	/** What it is, as the line under the name says it ("Playlist", "Smart playlist", "YouTube Music", "Mix"). */
	word?: string;
	/** An album's artist (searched too). */
	by?: string;
	songs?: number;
	/** When it came into the library (ms). */
	added?: number;
	/** When a song of it was last played on this computer (ms), as far as the history reaches. */
	played?: number;
	/** Kept on this computer (its songs are saved). */
	kept?: boolean;
	/** The folder it is in (a playlist's, when that folder exists). */
	folder?: number;
	/** What the window needs to draw it and open it. */
	of: T;
};

/**
 * A playlist a service made for the listener, as the id it was brought in with says (the core keeps it): Stash's own mixes
 * (`stash-mix-…`), Spotify's made-for-you lists (Spotify's own ids: `37i9dQZF1E…` its Mixes, Radios and Daily Mixes,
 * `37i9dQZEVX…` Discover Weekly and Release Radar, `37i9dQZF1F…` Your Top Songs) and YouTube Music's mixes (`RD…`). Spotify's
 * editors' lists (`37i9dQZF1DX…`), albums brought in as playlists, and everything else are playlists.
 */
export function serviceMix(external: string | null | undefined): boolean {
	if (!external) return false;
	if (external.startsWith('stash-mix-')) return true;
	if (external.startsWith('spotify-')) return /^spotify-37i9dQZ(F1E|EVX|F1F)/.test(external);
	return external.startsWith('youtube-RD');
}

/** When each song (by its key), album and artist (by their entry keys) was last played on this computer. */
export type Plays = { songs: Map<string, number>; albums: Map<string, number>; artists: Map<string, number> };

/**
 * The plays of this computer (another device's are only shown in History, as everywhere that reads this computer's own plays).
 * The history holds the latest few hundred plays: what was played before that is not known here.
 */
export function playsOf(history: readonly HistoryEntry[]): Plays {
	const out: Plays = { songs: new Map(), albums: new Map(), artists: new Map() };
	const later = (m: Map<string, number>, k: string, t: number) => {
		const had = m.get(k);
		if (had === undefined || t > had) m.set(k, t);
	};
	for (const h of history) {
		if (h.origin) continue;
		later(out.songs, h.item.key, h.playedAt);
		const al = albumLink(h.item);
		if (al) later(out.albums, `album:${al.sourceId}/${al.id}`, h.playedAt);
		const ar = artistLink(h.item);
		if (ar) later(out.artists, `artist:${ar.sourceId}/${ar.id}`, h.playedAt);
	}
	return out;
}

/** The last time any of these songs was played, or undefined when none is in the history. */
export function lastPlayed(items: readonly { key: string }[], songs: ReadonlyMap<string, number>): number | undefined {
	let best: number | undefined;
	for (const i of items) {
		const t = songs.get(i.key);
		if (t !== undefined && (best === undefined || t > best)) best = t;
	}
	return best;
}

/** The newest album of each artist (by the artist's id): when an artist came into the library, as far as their albums say. */
export function artistsAdded(albums: readonly { artist_id: number; added_ms: number }[]): Map<number, number> {
	const out = new Map<number, number>();
	for (const a of albums) {
		const had = out.get(a.artist_id);
		if (had === undefined || a.added_ms > had) out.set(a.artist_id, a.added_ms);
	}
	return out;
}

/** A folder as a thing of the list: played when its latest playlist was, added when its newest one was, as long as all of them. */
export function folderEntry<T>(key: string, name: string, children: readonly Entry[], of: T): Entry<T> {
	const max = (f: (e: Entry) => number | undefined) => children.reduce<number | undefined>((m, c) => (f(c) === undefined ? m : m === undefined ? f(c) : Math.max(m, f(c)!)), undefined);
	return { key, kind: 'folder', name, songs: children.reduce((n, c) => n + (c.songs ?? 0), 0), played: max((c) => c.played), added: max((c) => c.added), of };
}

// ---------------------------------------------------------------------------------------------------- the list

/** A chip lets it through. Liked songs are a playlist of sorts (and downloaded when kept); folders hold playlists. */
export function passes(e: Pick<Entry, 'kind' | 'kept'>, chip: Chip | null): boolean {
	switch (chip) {
		case null:
			return true;
		case 'playlists':
			return e.kind === 'playlist' || e.kind === 'folder' || e.kind === 'liked';
		case 'mixes':
			return e.kind === 'mix';
		case 'albums':
			return e.kind === 'album';
		case 'artists':
			return e.kind === 'artist';
		case 'downloaded':
			return !!e.kept && e.kind !== 'folder';
	}
}

/** What a search looks for (`q` folded), and whether a thing's name (or an album's artist) has it. */
const matcher = (q: string) => {
	const needle = fold(q);
	return (e: Pick<Entry, 'name' | 'by'>) => !needle || fold(e.name).includes(needle) || (!!e.by && fold(e.by).includes(needle));
};
/** The search matches its name (or an album's artist), as the Library's search does (accents and case aside). */
export const matches = (e: Pick<Entry, 'name' | 'by'>, q: string): boolean => matcher(q)(e);

const byName = (a: Entry, b: Entry) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base', numeric: true }) || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0);
/** Newest (biggest) first; an unknown value after every known one; equal or both unknown: undecided (0). */
const known = (x: number | undefined, y: number | undefined) => (x === undefined ? (y === undefined ? 0 : 1) : y === undefined ? -1 : y - x);

export function sorter(s: Sort): (a: Entry, b: Entry) => number {
	switch (s) {
		case 'recents':
			// Never played as far as the history reaches: after those played, the newest added first.
			return (a, b) => known(a.played, b.played) || known(a.added, b.added) || byName(a, b);
		case 'added':
			return (a, b) => known(a.added, b.added) || byName(a, b);
		case 'songs':
			return (a, b) => known(a.songs, b.songs) || byName(a, b);
		case 'az':
			return byName;
	}
}

/** One place of the list: a thing, or a folder with the playlists in it (shown under it while it is open). */
export type Node<T = unknown> = { entry: Entry<T>; pinned?: boolean; children?: Entry<T>[]; open?: boolean };

export type Source<T> = {
	/** The Liked songs (none: not shown). */
	liked?: Entry<T>;
	/** The pins whose target is there, in pin order. */
	pins: Entry<T>[];
	/** Everything else: playlists and mixes (those in a folder name it), albums and artists when they are read. */
	items: Entry<T>[];
	/** The folders, each with whether it is open. */
	folders: { entry: Entry<T>; open: boolean }[];
};
export type View = { chip: Chip | null; sort: Sort; q: string };

/**
 * The list for a chip, a sort and a search: Liked songs, the pins, then the rest sorted. With no chip (or Playlists) and no
 * search, the playlists in a folder are in it; a search or another chip lists them on their own. Albums and artists are many
 * (the whole library's), so with no chip they come in only for a search.
 */
export function arrange<T>(src: Source<T>, v: View): Node<T>[] {
	const q = v.q.trim();
	const hit = matcher(q);
	const ok = (e: Entry<T>) => passes(e, v.chip) && hit(e);
	const out: Node<T>[] = [];
	if (src.liked && ok(src.liked)) out.push({ entry: src.liked });
	const pinned = new Set<string>();
	for (const p of src.pins) {
		pinned.add(p.key);
		if (ok(p)) out.push({ entry: p, pinned: true });
	}
	const withFolders = (v.chip === null || v.chip === 'playlists') && !q;
	const folderIds = new Set(src.folders.map((f) => f.entry.key));
	const inShownFolder = (e: Entry<T>) => withFolders && e.folder !== undefined && folderIds.has(`folder:${e.folder}`);
	const many = (e: Entry<T>) => (e.kind === 'album' || e.kind === 'artist') && v.chip === null && !q;
	const rest: Node<T>[] = [];
	for (const e of src.items) {
		if (pinned.has(e.key) || inShownFolder(e) || many(e) || !ok(e)) continue;
		rest.push({ entry: e });
	}
	if (withFolders || (q && (v.chip === null || v.chip === 'playlists'))) {
		for (const f of src.folders) {
			if (!hit(f.entry)) continue;
			const id = f.entry.key.slice('folder:'.length);
			const children = src.items.filter((e) => String(e.folder) === id && (v.chip === null || e.kind === 'playlist')).sort(sorter(v.sort));
			rest.push({ entry: f.entry, children, open: f.open });
		}
	}
	// A search that names a folder lists the folder; its playlists are in it, not again on their own.
	if (q) {
		const listed = new Set(rest.filter((n) => n.children).map((n) => n.entry.key.slice('folder:'.length)));
		for (let i = rest.length - 1; i >= 0; i--) {
			const f = rest[i].entry.folder;
			if (!rest[i].children && f !== undefined && listed.has(String(f))) rest.splice(i, 1);
		}
	}
	const sort = sorter(v.sort);
	rest.sort((a, b) => sort(a.entry, b.entry));
	return [...out, ...rest];
}

/** How many rows a place draws (a folder: itself, and its playlists while open). */
export const rowsOf = (n: Pick<Node, 'children' | 'open'>): number => 1 + (n.open && n.children ? n.children.length : 0);

/** The first places of the list that make up at most `rows` rows (at least one place), for a list drawn a part at a time. */
export function upToRows<T>(nodes: readonly Node<T>[], rows: number): Node<T>[] {
	let n = 0;
	let i = 0;
	for (; i < nodes.length; i++) {
		n += rowsOf(nodes[i]);
		if (n > rows && i > 0) break;
	}
	return nodes.slice(0, i);
}

/** The row a key is drawn on (counting the rows of open folders), or -1 when it is not in the list (or in a shut folder). */
export function rowOf(nodes: readonly Node[], key: string): number {
	let r = 0;
	for (const n of nodes) {
		if (n.entry.key === key) return r;
		r++;
		if (n.open && n.children) {
			const i = n.children.findIndex((c) => c.key === key);
			if (i >= 0) return r + i;
			r += n.children.length;
		}
	}
	return -1;
}

/** The folder that holds a key while it is shut (its row says the open thing is in it), if any. */
export function shutFolderOf(nodes: readonly Node[], key: string): string | null {
	for (const n of nodes) if (n.children && !n.open && n.children.some((c) => c.key === key)) return n.entry.key;
	return null;
}

// ---------------------------------------------------------------------------------------------------- the page on show

/** The key of what the window shows, as the list names it ('' for a page that is none of the list's). */
export function currentKey(pathname: string, search: string): string {
	const dec = (s: string) => {
		try {
			return decodeURIComponent(s);
		} catch {
			return s;
		}
	};
	let m = pathname.match(/^\/(playlist|mix)\/([^/]+)\/?$/);
	if (m) return `${m[1]}:${dec(m[2])}`;
	m = pathname.match(/^\/(album|artist)\/([^/]+)\/([^/]+)\/?$/);
	if (m) return `${m[1]}:${dec(m[2])}/${dec(m[3])}`;
	if (pathname === '/library') {
		const p = new URLSearchParams(search);
		if (p.get('tab') === 'likes') return 'liked';
		const f = p.get('folder');
		if (p.get('tab') === 'playlists' && f) return `folder:${f}`;
	}
	return '';
}

// ---------------------------------------------------------------------------------------------------- the line under a name

/** The line under a name: its kind (left out when narrow or compact) and the rest ("111 songs", "Radiohead"). */
export function subLine(e: Pick<Entry, 'kind' | 'word' | 'songs' | 'by'>, songsWord: (n: number) => string): { word: string | null; text: string } {
	switch (e.kind) {
		case 'liked':
			return { word: null, text: songsWord(e.songs ?? 0) };
		case 'album':
			return { word: 'Album', text: e.by ?? '' };
		case 'artist':
			return { word: null, text: 'Artist' };
		case 'folder':
			return { word: null, text: '' };
		default:
			return { word: e.word ?? (e.kind === 'mix' ? 'Mix' : 'Playlist'), text: songsWord(e.songs ?? 0) };
	}
}

// ---------------------------------------------------------------------------------------------------- the arrow keys

export type Box = { left: number; top: number; width: number; height: number };

/**
 * The row or tile the arrow keys go to from `at` (places on the screen, in reading order): Up and Down to the nearest one in
 * the row above or below (a grid's column is kept; a list's rows are one per line), Left and Right to the one before or after
 * (a grid's), Home and End to the first and last. -1: stay.
 */
export function stepTo(boxes: readonly Box[], at: number, key: 'ArrowUp' | 'ArrowDown' | 'ArrowLeft' | 'ArrowRight' | 'Home' | 'End'): number {
	if (!boxes.length) return -1;
	if (key === 'Home') return 0;
	if (key === 'End') return boxes.length - 1;
	if (at < 0 || at >= boxes.length) return 0;
	if (key === 'ArrowLeft') return at > 0 ? at - 1 : -1;
	if (key === 'ArrowRight') return at < boxes.length - 1 ? at + 1 : -1;
	const me = boxes[at];
	const cx = me.left + me.width / 2;
	const down = key === 'ArrowDown';
	// The nearest line above or below, then the box on it whose middle is nearest this one's.
	let line: number | null = null;
	for (const b of boxes) {
		const beyond = down ? b.top >= me.top + me.height / 2 : b.top + b.height <= me.top + me.height / 2;
		if (!beyond) continue;
		if (line === null || (down ? b.top < line : b.top > line)) line = b.top;
	}
	if (line === null) return -1;
	let best = -1;
	let dist = Infinity;
	boxes.forEach((b, i) => {
		if (Math.abs(b.top - line!) > 2) return;
		const d = Math.abs(b.left + b.width / 2 - cx);
		if (d < dist) {
			dist = d;
			best = i;
		}
	});
	return best;
}
