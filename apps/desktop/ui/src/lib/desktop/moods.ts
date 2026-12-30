/**
 * YouTube Music's moods and genres ("Chill", "Focus", "Jazz"): the tiles the Search page shows before anything is typed, as Stash for
 * Android does (MoodsRepository). The tiles are read once a day and kept, so they are there at once; a tile's page is read when it
 * is opened. Each tile shows two covers from its own page, and such a page is 2 to 3 MB for YouTube to send: covers are kept for a
 * week, read only for the tiles on screen, two pages at a time.
 */
import type { TubeMood, TubeMoods, TubeShelf, TubeTile } from '../core';

/** Where the tiles and covers are kept (this window's localStorage). */
export type Keep = { get(key: string): string | null; set(key: string, value: string): void };
export type Asks = { moods(): Promise<TubeMoods>; mood(params: string): Promise<TubeMood> };

export const TILES_KEY = 'stash.moods.tiles';
export const COVERS_KEY = 'stash.moods.covers';
/** A page is shown this long before it is read again. */
export const PAGE_MS = 30 * 60 * 1000;
const PAGES_KEPT = 6;
/** After a read of the tiles that got no answer, the next waits this long. */
export const RETRY_MS = 60 * 60 * 1000;
export const COVER_DAYS = 7;
/** Pages read for covers at once. A tile the listener opens never waits for them. */
export const COVERS_AT_ONCE = 2;
const COVERS_PER_TILE = 2;

type KeptTiles = TubeMoods & { day: number; failedAt: number };
type KeptCover = { urls: string[]; day: number };

const NONE: TubeMoods = { moods: [], genres: [] };

/** The day where the listener is, counted: the tiles change with it. */
export const dayOf = (ms: number): number => Math.floor((ms - new Date(ms).getTimezoneOffset() * 60_000) / 86_400_000);

/** A picture at the size a tile's cover is drawn (YouTube's picture hosts give any size); another address as it came. */
export const small = (url: string): string =>
	/^https:\/\/(lh3|yt3)\.googleusercontent\.com\//.test(url) ? url.replace(/=w\d+-h\d+/, '=w128-h128') : /^https:\/\/yt3\.ggpht\.com\//.test(url) ? url.replace(/=s\d+/, '=s128') : url;

/** The first two different pictures of a page, shelf after shelf: a mood's first playlists', a genre's first songs'. */
export function coversOf(shelves: readonly TubeShelf[]): string[] {
	const out: string[] = [];
	for (const s of shelves)
		for (const c of s.cards) {
			const art = c.kind === 'song' ? c.song.art : c.kind === 'album' ? c.album.art : c.kind === 'artist' ? c.artist.art : c.playlist.art;
			const url = art ? small(art) : '';
			if (url && !out.includes(url)) out.push(url);
			if (out.length === COVERS_PER_TILE) return out;
		}
	return out;
}

/** YouTube's colour for a tile lifted toward a middle grey, so a title reads on a deep red as on a pale yellow. */
export function tint(color: string | null): string {
	const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(color ?? '');
	const rgb = m ? m.slice(1).map((h) => parseInt(h, 16)) : [0, 0, 0];
	if (rgb.every((c) => c === 0)) return 'rgb(58 58 68)';
	return `rgb(${rgb.map((c) => Math.min(220, Math.max(40, Math.round(c + (170 - c) * 0.45)))).join(' ')})`;
}

/** The page a tile opens in the window; its name goes along, so the page has its title before YouTube answers. */
export const moodHref = (t: Pick<TubeTile, 'params' | 'title'>): string => `/mood/${encodeURIComponent(t.params)}?name=${encodeURIComponent(t.title)}`;

const isTile = (v: unknown): v is TubeTile => {
	const t = v as TubeTile | null;
	return typeof t === 'object' && t !== null && typeof t.title === 'string' && typeof t.params === 'string' && (t.color === null || typeof t.color === 'string');
};
const tilesIn = (v: unknown): TubeTile[] => (Array.isArray(v) ? v.filter(isTile) : []);

export class MoodBook {
	#pages = new Map<string, { at: number; page: TubeMood }>();
	/** The pages being read, so that a tile opened while its covers are being read takes that read's page. */
	#reading = new Map<string, Promise<TubeMood>>();
	#tiles: Promise<TubeMoods> | null = null;
	#turns = 0;
	#waiting: (() => void)[] = [];

	constructor(
		private keep: Keep,
		private ask: Asks,
		private now: () => number = Date.now
	) {}

	#kept(): KeptTiles | null {
		try {
			const v = JSON.parse(this.keep.get(TILES_KEY) ?? 'null');
			if (typeof v !== 'object' || v === null) return null;
			return { day: Number(v.day) || 0, failedAt: Number(v.failedAt) || 0, moods: tilesIn(v.moods), genres: tilesIn(v.genres) };
		} catch {
			return null;
		}
	}

	/** The tiles as they were last read, yesterday's included: what is shown at once. */
	saved(): TubeMoods {
		const kept = this.#kept();
		return kept ? { moods: kept.moods, genres: kept.genres } : NONE;
	}

	/** Today's tiles: the kept ones when they were read today, else YouTube is asked. It never fails: with no answer the kept ones stay. */
	tiles(): Promise<TubeMoods> {
		return (this.#tiles ??= this.#readTiles().finally(() => (this.#tiles = null)));
	}

	async #readTiles(): Promise<TubeMoods> {
		const kept = this.#kept();
		const day = dayOf(this.now());
		const old = this.saved();
		if (kept?.day === day) return old;
		if (kept && kept.failedAt > 0 && this.now() - kept.failedAt >= 0 && this.now() - kept.failedAt < RETRY_MS) return old;
		try {
			const fresh = await this.ask.moods();
			// An answer without one of the grids never empties what was there: yesterday's tiles still open their pages.
			const tiles = { moods: fresh.moods.length ? fresh.moods : old.moods, genres: fresh.genres.length ? fresh.genres : old.genres };
			this.keep.set(TILES_KEY, JSON.stringify({ day, failedAt: 0, ...tiles }));
			return tiles;
		} catch {
			this.keep.set(TILES_KEY, JSON.stringify({ day: kept?.day ?? 0, failedAt: this.now(), ...old }));
			return old;
		}
	}

	/** The page a tile opens. Fails with the core's words when YouTube gave none. */
	page(params: string): Promise<TubeMood> {
		const kept = this.#pages.get(params);
		if (kept && this.now() - kept.at < PAGE_MS) return Promise.resolve(kept.page);
		let read = this.#reading.get(params);
		if (!read) {
			read = this.ask
				.mood(params)
				.then((page) => {
					// An empty page is not kept: the next time it is opened, YouTube is asked again.
					if (page.shelves.length) {
						this.#pages.delete(params);
						this.#pages.set(params, { at: this.now(), page });
						for (const oldest of this.#pages.keys()) {
							if (this.#pages.size <= PAGES_KEPT) break;
							this.#pages.delete(oldest);
						}
						this.#keepCovers(params, coversOf(page.shelves));
					}
					return page;
				})
				.finally(() => this.#reading.delete(params));
			this.#reading.set(params, read);
		}
		return read;
	}

	#covers(): Record<string, KeptCover> {
		try {
			const v = JSON.parse(this.keep.get(COVERS_KEY) ?? '{}') as Record<string, KeptCover>;
			return Object.fromEntries(Object.entries(v ?? {}).filter(([, c]) => Array.isArray(c?.urls) && c.urls.every((u) => typeof u === 'string') && typeof c.day === 'number'));
		} catch {
			return {};
		}
	}

	#keepCovers(params: string, urls: string[]) {
		const saved = this.saved();
		const tiles = new Set([...saved.moods, ...saved.genres].map((t) => t.params));
		// The covers of a tile that is gone (a season's) go with this write.
		const kept = Object.entries(this.#covers()).filter(([p]) => !tiles.size || tiles.has(p));
		this.keep.set(COVERS_KEY, JSON.stringify({ ...Object.fromEntries(kept), [params]: { urls, day: dayOf(this.now()) } }));
	}

	/** Every tile's kept covers, however old: what the tiles show at once. */
	savedCovers(): Record<string, string[]> {
		return Object.fromEntries(Object.entries(this.#covers()).map(([p, c]) => [p, c.urls]));
	}

	#fresh(params: string): string[] | null {
		const c = this.#covers()[params];
		const age = c ? dayOf(this.now()) - c.day : -1;
		return c && age >= 0 && age < COVER_DAYS ? c.urls : null;
	}

	/**
	 * A tile's covers: the kept ones while they are under a week old, else from its page, two pages at a time. `wanted` is asked once
	 * its turn comes: a tile that left the screen while it waited is not read. Null when nothing was read; what was kept stays.
	 */
	async covers(params: string, wanted: () => boolean = () => true): Promise<string[] | null> {
		const kept = this.#fresh(params);
		if (kept) return kept;
		if (this.#turns >= COVERS_AT_ONCE) await new Promise<void>((go) => this.#waiting.push(go));
		else this.#turns++;
		try {
			const came = this.#fresh(params);
			if (came) return came;
			if (!wanted()) return null;
			await this.page(params);
			return this.#fresh(params);
		} catch {
			return null;
		} finally {
			// The turn goes to the next one waiting, else it is free again.
			const next = this.#waiting.shift();
			if (next) next();
			else this.#turns--;
		}
	}
}
