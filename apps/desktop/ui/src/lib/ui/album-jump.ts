/**
 * "Go to album" for a song that doesn't know its album's page: one brought in from another service or the phone comes as its words
 * (title, artist, perhaps the album's name), and an add-on may name an album without an id for it. The page is looked up when it is
 * asked for, and never guessed: the albums that may be the one are opened, and the one with the song on it is it. Without the song,
 * only the one album of exactly that name by that very artist will do. A song that names no album goes to the album a search says
 * that very song is on. No such album, or no answer in time, is null, and the caller searches for the words instead.
 */
import { fold, LIBRARY_SOURCE, type BrowseLink } from '../identity';
import { primaryArtist } from './artist-jump';

export type AlbumSong = { title: string; artist: string; album?: string; isrc?: string; durationMs?: number };
/** What a search answers, as far as this needs it: its albums, and its songs with the album page each knows. */
export type AlbumsFound = {
	albums: { sourceId: string; id: string; title: string; artist: string }[];
	songs: (AlbumSong & { page: BrowseLink | null })[];
};
export type AlbumLookup = {
	search: (q: string) => Promise<AlbumsFound>;
	/** The songs on an album's page. */
	songsOn: (page: BrowseLink) => Promise<{ title: string; artist?: string; isrc?: string }[]>;
};

/** How long a click waits for the lookup before it settles for the search page. */
export const ALBUM_WAIT_MS = 6_000;
/** Albums of one search that are opened to look for the song. */
const MAX_OPENED = 4;
/** A release this short is a single or its B-sides: one named like the album isn't the album. */
const SINGLE_SONGS = 3;

/** Words as they are compared; a name that is only signs ("=", "÷", "!!!") by its signs, or every such name would be the same. */
const key = (s: string) => fold(s) || s.normalize('NFKC').toLowerCase().replace(/\s+/g, ' ').trim();

const EDITION = /^(?:deluxe|super|expanded|extended|remaster(?:ed)?|anniversary|bonus|special|collectors?|limited|legacy|reissue|edition|version|tracks?|dis[ck]|cd|digital|explicit|clean|mono|stereo|single|ep|the|original|years?|\d{1,4}(?:st|nd|rd|th)?)$/;
const EDITION_MARK = /\b(?:deluxe|expanded|extended|remaster(?:ed)?|anniversary|bonus|special|collectors?|limited|legacy|reissue|edition|dis[ck]|cd|explicit|clean|mono|stereo|single|ep)\b/;
const SUFFIX = /\s*(?:\(([^()]*)\)|\[([^[\]]*)\]|\s[-–—]\s+([^-–—]*))\s*$/;
/** A name without what services add to it: "Blonde (Deluxe Edition)" and "Blonde - Single" are "blonde". What tells one album from another stays: "(Live)", "(Volume 2)", "(Blue Album)", "(Taylor's Version)". */
function bare(name: string): string {
	let out = name.trim();
	for (let m = SUFFIX.exec(out); m && m.index > 0; m = SUFFIX.exec(out)) {
		const said = fold((m[1] ?? m[2] ?? m[3] ?? '').replace(/['’]/g, ''));
		if (!EDITION_MARK.test(said) || !said.split(' ').every((w) => EDITION.test(w))) break;
		out = out.slice(0, m.index).trim();
	}
	return key(out);
}

const VARIOUS = /^various( artists)?$/;
/** A credit without its guests: "Drake feat. Rihanna" is Drake. */
const lead = (credit: string) => credit.split(/\s+[([]?(?:feat\.?|ft\.?|featuring)\s/i)[0]!.trim() || credit.trim();
/** "Simon & Garfunkel", "Simon and Garfunkel": one name. */
const whole = (credit: string) => key(lead(credit).replace(/\band\b/gi, ' '));
/** The names a credit may begin with: "Earth, Wind & Fire" with "Earth" and with "Earth, Wind". */
function starts(credit: string): string[] {
	const names = lead(credit).split(/\s*(?:[,&;/+]|\b(?:x|with|and|vs)\b\.?)\s*/i).filter((n) => n.trim());
	return names.slice(1).map((_, i) => key(names.slice(0, i + 1).join(' ')));
}
/**
 * Whether two credits are one act: 'same' name, or one 'part' of the other ("Paper Moons" and "Paper Moons, Coral Choir"). A part
 * proves nothing alone, as a band's own name reads like a list too: "Earth" is not "Earth, Wind & Fire".
 */
function act(a: string, b: string): 'same' | 'part' | null {
	const [x, y] = [whole(a), whole(b)];
	return x === y ? 'same' : starts(a).includes(y) || starts(b).includes(x) ? 'part' : null;
}
/** 3: the name as written. 2: the same words. 1: another edition of it. 0: another name. */
const nameMatch = (found: string, wanted: string) =>
	found.trim().toLowerCase() === wanted.trim().toLowerCase() ? 3 : key(found) === key(wanted) ? 2 : bare(found) === bare(wanted) ? 1 : 0;

const sameIsrc = (a: { isrc?: string }, b: { isrc?: string }) => !!a.isrc && a.isrc.toUpperCase() === b.isrc?.toUpperCase();

/** The answer, or null when it fails or takes longer than `ms`. */
const soon = <T>(answer: Promise<T>, ms: number): Promise<T | null> => Promise.race([answer.catch(() => null), new Promise<null>((r) => setTimeout(() => r(null), ms))]);

/** What to search for when no page is found: the album and its artist, or the song when it names no album. */
export const albumQuery = (s: AlbumSong): string => `${lead(s.artist)} ${s.album?.trim() || s.title}`.trim();

export async function albumPage(song: AlbumSong, { search, songsOn }: AlbumLookup, waitMs = ALBUM_WAIT_MS): Promise<BrowseLink | null> {
	const album = song.album?.trim();
	if (!whole(song.artist) || !(album || song.title.trim())) return null;
	/** Asks with the artist as credited, then with the first name of a credit that may be several ("A, B & C"), until one finds something. */
	async function ask<T>(words: string, take: (r: AlbumsFound) => Promise<T | null> | T | null): Promise<T | null> {
		const by = [...new Set([lead(song.artist), primaryArtist(song.artist)])];
		for (const artist of by) {
			const found = await search(`${artist} ${words}`.trim()).then(take, () => null);
			if (found) return found;
		}
		return null;
	}

	/** The page of the album called `name` in what a search answered. */
	async function pageIn(r: AlbumsFound, name: string): Promise<BrowseLink | null> {
		const said = [
			...r.albums.map((a) => ({ page: { sourceId: a.sourceId, id: a.id }, artist: a.artist, name: nameMatch(a.title, name) })),
			...r.songs.flatMap((s) => (s.page && s.album ? [{ page: s.page, artist: s.artist, name: nameMatch(s.album, name) }] : []))
		].map((a) => ({ ...a, by: act(a.artist, song.artist), various: VARIOUS.test(fold(a.artist)) }));
		const score = (a: (typeof said)[number]) => (a.by === 'same' ? 10 : 0) + a.name;
		const seen = new Set<string>();
		const maybe = said
			.filter((a) => a.name && (a.by || a.various))
			.sort((a, b) => score(b) - score(a))
			.filter((a) => !seen.has(`${a.page.sourceId}|${a.page.id}`) && seen.add(`${a.page.sourceId}|${a.page.id}`))
			.slice(0, MAX_OPENED);
		const songs = await Promise.all(maybe.map((a) => soon(songsOn(a.page), waitMs / 2)));
		const has = (i: number) =>
			!!songs[i]?.some((t) => sameIsrc(t, song) || (bare(t.title) === bare(song.title) && (!maybe[i]!.various || !!act(t.artist ?? '', song.artist))));
		const on = maybe.findIndex((_, i) => has(i));
		if (on >= 0) return maybe[on]!.page;
		// None has the song by that title. The one album of exactly that name by that artist is still the one the song says it is on
		// (its title may be written otherwise there, or its page didn't answer). Not so a single of the album's name, or an album named
		// like the artist, who may have several; and of two there is no telling.
		const own = key(name) === whole(song.artist);
		const exact = maybe.filter((a, i) => a.by === 'same' && a.name > 1 && !(songs[i] && (own || songs[i].length <= SINGLE_SONGS)));
		const best = exact.filter((a) => a.name === exact[0]!.name);
		const mine = best.filter((a) => a.page.sourceId === LIBRARY_SOURCE); // the library's copy, before the catalogue's page of the same album
		return mine.length === 1 || best.length === 1 ? (mine[0] ?? best[0]!).page : null;
	}
	const byName = (name: string) => ask(name, (r) => pageIn(r, name));

	const look = async (): Promise<BrowseLink | null> => {
		const hit = album ? await byName(album) : null;
		if (hit) return hit;
		return ask(song.title, async (r) => {
			const title = bare(song.title);
			const same = r.songs
				.flatMap((s) => {
					const by = bare(s.title) === title ? act(s.artist, song.artist) : null;
					const named = album && s.album ? nameMatch(s.album, album) : 0;
					// credited to a part of the act: the same song only when it is as long, or on the album this one names
					const near = !!s.durationMs && !!song.durationMs && Math.abs(s.durationMs - song.durationMs) <= 3000;
					const sure = sameIsrc(s, song) || by === 'same';
					return sure || (by === 'part' && (near || named)) ? [{ ...s, rank: named + (sure ? 10 : 0), named }] : [];
				})
				.sort((a, b) => b.rank - a.rank);
			// an album's name is known: only a page of that album will do (the song may be on a compilation too)
			const there = same.find((s) => s.page && (!album || s.named));
			if (there || album) return there?.page ?? null;
			// found, with its album's name but no page (a search's songs name their album only): that album is looked for by its name
			const name = same.find((s) => s.album?.trim())?.album?.trim();
			return name ? ((await pageIn(r, name)) ?? (await byName(name))) : null;
		});
	};
	return soon(look(), waitMs);
}
