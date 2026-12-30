/**
 * How a search's answers are put in order: which artist or album is the card at the top, which artists are shown and in what
 * order, and which songs come first. Pure (no core, no window): everything is tested in rank.test.ts.
 *
 * Two things a library brought in from YouTube holds make a plain merge read badly, and both are handled here:
 *  - a video somebody uploaded, kept as a song whose "artist" is the uploader's channel ("John Frusciante - Dissolve" by
 *    "JohnFrusciantetv"). Such a row is a song still, but never ahead of the catalogue's own;
 *  - the uploader's channel, listed among the artists. It is not who the listener is looking for.
 *
 * With YouTube Music as the catalogue, what was found is also put in order by how well it answers the words typed, as Stash
 * for Android does (relevance, below): the albums (and a loose one dropped when another has every word), the songs of each
 * source before they are merged, and the names the card at the top and the artists are read by.
 */
import { fold, nameWords } from '../identity';
import type { LibraryItem } from '../identity';
import { TOP_LIMIT, mergeTop } from './search';
import type { SearchAlbum, SearchArtist, SearchSection, TopPick } from './search';

/** A name as it is compared: folded, and without a leading article ("lanterns" names The Lanterns). */
const ARTICLE = /^(?:the|a|an)\s+(?=\S)/;
export const bare = (s: string) => fold(s).replace(ARTICLE, '');
/** One album: the same title by the same artist, its signs counted ("÷ (Deluxe)" is not "- (Deluxe)": identity.ts nameWords). */
const albumKey = (a: SearchAlbum) => [a.title, a.artist].map((s) => nameWords(s).replace(ARTICLE, '')).join('|');
const wordsOf = (s: string) => bare(s).split(' ').filter(Boolean);

/** The last word typed may still be being typed: it counts as the start of a word from this many letters on. */
const PREFIX_FROM = 3;

/**
 * How well a name answers what was typed:
 *  3  it is what was typed ("john frusciante");
 *  2  every word typed is one of its words ("frusciante");
 *  1  as 2, but the last word typed is only the start of one of its words ("frusc");
 *  0  it is not named.
 */
export function nameMatch(name: string, typed: string): 0 | 1 | 2 | 3 {
	const want = wordsOf(typed);
	const have = wordsOf(name);
	if (!want.length || !have.length) return 0;
	if (want.join(' ') === have.join(' ')) return 3;
	const left = [...have];
	let whole = true;
	for (let i = 0; i < want.length; i++) {
		const w = want[i];
		let at = left.indexOf(w);
		if (at < 0 && i === want.length - 1 && w.length >= PREFIX_FROM) {
			at = left.findIndex((h) => h.startsWith(w));
			if (at >= 0) whole = false;
		}
		if (at < 0) return 0;
		left.splice(at, 1);
	}
	return whole ? 2 : 1;
}

/** The words of a name that were not typed: "John Frusciante, Josh Klinghoffer" has more of them than "John Frusciante". */
const extraWords = (name: string, typed: string) => Math.max(0, wordsOf(name).length - wordsOf(typed).length);

/** A picture that is a frame of a YouTube video (a catalogue's cover never is). */
export const videoFrame = (art: string | null | undefined) => !!art && /^https?:\/\/(?:[\w-]+\.)*ytimg\.com\/vi(?:_webp)?\//i.test(art);

/** A library song that is somebody's upload: it is on no album and its picture is a frame of the video. */
export const uploadRow = (r: { album_id?: number | null; art?: string | null }) => (r.album_id === null || r.album_id === undefined) && videoFrame(r.art);

/** A library artist that is an uploader's channel: no albums, and its picture is a frame of one of the videos. */
export const channelArtist = (a: { albums: number; art?: string | null }) => a.albums === 0 && videoFrame(a.art);

// ------------------------------------------------------------------------------------------------ relevance

/*
 * How well a result answers what was typed, read as Stash for Android's Search tab reads it (SearchRanking.kt there, kept in
 * step): used when YouTube Music is the catalogue searched. Read alike: case, accents and a few letters with no accent to strip
 * ("Mø" is "mo", "Straße" is "strasse"), apostrophes ("Don't" is "dont"), punctuation (a space; but a dot between letters joins
 * them, "R.E.M." is "rem", and "AC/DC" is "ac dc" and "acdc"), and "&" is "and". "the", "a", "an", "and" and "of" are never
 * needed, unless nothing else was typed ("The The"). Not handled: misspellings, "2" against "two", words run together that the
 * name spells apart ("pinkfloyd").
 */
const STOP_WORDS = new Set(['the', 'a', 'an', 'and', 'of']);
/** Letters NFKD leaves whole: no accent to strip, but read as these. */
const LETTER_FOLDS: [RegExp, string][] = [
	[/ø/g, 'o'],
	[/æ/g, 'ae'],
	[/œ/g, 'oe'],
	[/ß/g, 'ss'],
	[/ł/g, 'l'],
	[/đ/g, 'd'],
	[/ð/g, 'd'],
	[/þ/g, 'th'],
	[/ı/g, 'i']
];
const NON_WORD = /[^\p{L}\p{N}]+/u;

function folded(text: string, joinDots = true): string {
	let s = text.normalize('NFKD').replace(/\p{M}+/gu, '').toLowerCase();
	for (const [from, to] of LETTER_FOLDS) s = s.replace(from, to);
	s = s.replace(/['‘’`´]/g, '');
	if (joinDots) s = s.replace(/(\p{L})\.(?=\p{L})/gu, '$1');
	return s.replace(/&/g, ' and ');
}

/** A text's words, as relevance reads them. */
export const relevanceWords = (text: string) => folded(text).split(NON_WORD).filter(Boolean);
/** The words without the ones never needed; all of them when that is all there is. */
const meaningful = (words: string[]) => {
	const kept = words.filter((w) => !STOP_WORDS.has(w));
	return kept.length ? kept : words;
};
/** A name's words to find typed ones in: each chunk between spaces split at its punctuation, and joined up ("AC/DC": ac, dc, acdc). */
const findable = (text: string) =>
	folded(text, false)
		.split(/\s+/)
		.flatMap((chunk) => {
			const parts = chunk.split(NON_WORD).filter(Boolean);
			return parts.length > 1 ? [...parts, parts.join('')] : parts;
		});

/** What was typed, as relevance reads it: the words a result needs, and whether the last may be the start of a word. */
export type Typed = { words: string[]; lastIsPrefix: boolean };
export function typedWords(typed: string): Typed {
	const all = relevanceWords(typed);
	const words = meaningful(all);
	const last = all[all.length - 1];
	return { words, lastIsPrefix: last !== undefined && last.length >= PREFIX_FROM && words[words.length - 1] === last };
}

/** How a result answers what was typed: `found` of the `wanted` words; `exact` and `byPrefix` as `tierOf` reads them. */
export type Relevance = { found: number; wanted: number; exact: boolean; byPrefix: boolean };

/**
 *  3  the name is what was typed: alone, or with the first of its others (its artist) either way round, or its part before a
 *     bracket, " - " or a colon is ("love poetry and revolution" is "Love, Poetry And Revolution: A Journey Through…");
 *  2  every typed word is one of its words (the name's or its others');
 *  1  as 2, but the last typed word only starts one of them;
 *  0  some typed words are missing.
 */
export const tierOf = (r: Relevance): 0 | 1 | 2 | 3 => (r.wanted === 0 || r.found < r.wanted ? 0 : r.exact ? 3 : r.byPrefix ? 1 : 2);

const TITLE_TAIL = /\s[-–—]\s|[([:]/;
/** A name, and its part before the first bracket, " - " or colon ("Hey Jude - Remastered 2015" is "Hey Jude" as typed). */
const titleForms = (name: string) => {
	const at = name.search(TITLE_TAIL);
	const base = at > 0 ? name.slice(0, at) : '';
	return base.trim() ? [name, base] : [name];
};
const sameWords = (text: string, t: Typed) => {
	const w = meaningful(relevanceWords(text));
	return w.length === t.words.length && w.every((x, i) => x === t.words[i]);
};

/** How `name` (a title, an artist's name), with `others` (its artist, its album), answers what was typed. */
export function relevance(t: Typed, name: string, others: string[] = []): Relevance {
	if (!t.words.length) return { found: 0, wanted: 0, exact: false, byPrefix: false };
	const pool = [name, ...others].flatMap(findable);
	let found = 0;
	let byPrefix = false;
	t.words.forEach((w, i) => {
		let at = pool.indexOf(w);
		if (at < 0 && t.lastIsPrefix && i === t.words.length - 1) {
			at = pool.findIndex((h) => h.startsWith(w));
			if (at >= 0) byPrefix = true;
		}
		if (at >= 0) {
			found++;
			pool.splice(at, 1);
		}
	});
	const first = others[0];
	const exact =
		found === t.words.length &&
		!byPrefix &&
		titleForms(name).some((title) => sameWords(title, t) || (first !== undefined && (sameWords(`${title} ${first}`, t) || sameWords(`${first} ${title}`, t))));
	return { found, wanted: t.words.length, exact, byPrefix };
}

/** `items` best first: by tier, then by how many typed words were found. Those that answer alike keep the order they came in. */
export function byRelevance<T>(items: T[], of: (item: T) => Relevance): T[] {
	return items
		.map((item, i) => ({ item, i, r: of(item) }))
		.sort((p, q) => tierOf(q.r) - tierOf(p.r) || q.r.found - p.r.found || p.i - q.i)
		.map((x) => x.item);
}

const albumRelevance = (t: Typed, a: SearchAlbum) => relevance(t, a.title, [a.artist]);
const songRelevance = (t: Typed, it: LibraryItem) => relevance(t, it.title, it.album ? [it.artist, it.album] : [it.artist]);

/** Songs best first by relevance (the words of the title, the artist and the album together); alike, in the order they came. */
export function rankSongs(items: LibraryItem[], typed: string): LibraryItem[] {
	const t = typedWords(typed);
	return byRelevance(items, (it) => songRelevance(t, it));
}

/** How the catalogues name a compilation's artist: never "the same artist" as another album's. */
const VARIOUS_ARTISTS = new Set(['various artists', 'various', 'verschiedene interpreten', 'multi artistes', 'va']);
const artistKey = (name: string) => relevanceWords(name).join(' ');

/**
 * The albums to show, best first: merged as mergeAlbums does (one card for an album the library and the catalogue both have,
 * the library's), then by relevance, the library's first among albums that answer alike.
 * When an album has every typed word, the catalogue's albums with fewer than half of them are left out ("love poetry and
 * revolution" keeps the compilation, not albums that only share "love"), except the other albums of that album's artist ("the
 * weeknd blinding lights" keeps After Hours beside the single). Various Artists is nobody's: no album is kept for being theirs.
 * An album of the library is never left out: it is the listener's, and only goes down the row.
 */
export function rankAlbums(mine: SearchAlbum[], theirs: SearchAlbum[], typed: string): SearchAlbum[] {
	const t = typedWords(typed);
	const ranked = byRelevance(mergeAlbums(mine, theirs), (a) => albumRelevance(t, a));
	const complete = ranked.filter((a) => tierOf(albumRelevance(t, a)) > 0);
	if (!complete.length) return ranked;
	const owned = new Set(mine);
	const theirArtists = new Set(complete.map((a) => artistKey(a.artist)).filter((k) => k && !VARIOUS_ARTISTS.has(k)));
	return ranked.filter((a) => {
		const r = albumRelevance(t, a);
		return owned.has(a) || r.found * 2 >= r.wanted || theirArtists.has(artistKey(a.artist));
	});
}

/** How many of the albums YouTube Music's "Albums" filter finds are taken (its first; the core gives no more). */
export const FILTERED_ALBUMS = 10;

/**
 * YouTube Music's albums for the row, before rankAlbums puts them in order with the library's: those its search for
 * everything found (the album of its card first, as the core lists it), then the first `cap` its "Albums" filter found, each
 * album once (the same page, or the same title and artist: the first kept).
 */
export function mergeTubeAlbums(found: SearchAlbum[], filtered: SearchAlbum[], cap = FILTERED_ALBUMS): SearchAlbum[] {
	const ids = new Set<string>();
	const names = new Set<string>();
	const out: SearchAlbum[] = [];
	for (const a of [...found, ...filtered.slice(0, cap)]) {
		const name = albumKey(a);
		if (ids.has(a.id) || names.has(name)) continue;
		ids.add(a.id);
		names.add(name);
		out.push(a);
	}
	return out;
}

/**
 * How the card at the top and the artists read a name against what was typed: `byName` (nameMatch, the name's words alone), or
 * `byWords` (relevance: "&" is "and", "the/a/an/and/of" are never needed, and an album is named by its title and its artist
 * together, "dark side pink floyd"). byWords is used when YouTube Music is the catalogue; byName everywhere else, as before.
 */
export type Matcher = { name: (name: string, typed: string) => 0 | 1 | 2 | 3; album: (a: SearchAlbum, typed: string) => 0 | 1 | 2 | 3 };
export const byName: Matcher = { name: nameMatch, album: (a, typed) => nameMatch(a.title, typed) };
export const byWords: Matcher = {
	name: (name, typed) => tierOf(relevance(typedWords(typed), name)),
	album: (a, typed) => tierOf(albumRelevance(typedWords(typed), a))
};

// ------------------------------------------------------------------------------------------------ artists, albums, the card at the top, songs

export type RankedArtist = SearchArtist & { /** An uploader's channel (a library artist only). */ channel?: boolean };

/**
 * The artists to show, best first. The same artist from the library and from the catalogue is one card: the library's (its page
 * has the listener's songs and the catalogue's), with the catalogue's picture when the library has none. Then by how well the
 * name answers what was typed, a real artist before a channel, a name with fewer other words first, and otherwise the order
 * they came in (the library's, then the catalogue's). `first`: the artist the catalogue put first, when it did; when the
 * typed words name them, they lead the list.
 * Channels are left out when anybody else is found, unless the channel's name is what was typed. So is a list of artists
 * ("A, B") when one of them is shown by themselves.
 * `by`: how a name is read against what was typed (byName unless YouTube Music is the catalogue).
 */
export function rankArtists(mine: RankedArtist[], theirs: SearchArtist[], typed: string, first?: SearchArtist | null, by: Matcher = byName): RankedArtist[] {
	const byName = new Map<string, RankedArtist>();
	const out: RankedArtist[] = [];
	const mineKeys = new Set<RankedArtist>(mine);
	const add = (a: RankedArtist) => {
		const name = bare(a.name);
		const had = byName.get(name);
		if (!had) {
			const copy = { ...a };
			byName.set(name, copy);
			out.push(copy);
			return;
		}
		// The catalogue's picture is of the artist; the library's is the cover of one of their songs.
		if (a.artwork && !mineKeys.has(a)) had.artwork = a.artwork;
		// So is its spelling of the name ("Björk" for a library's "Bjork").
		if (!mineKeys.has(a)) had.name = a.name;
		// The catalogue knows this name as an artist: it is one, whatever its picture in the library is.
		if (had.channel && !a.channel) had.channel = false;
	};
	for (const a of mine) add(a);
	if (first) add(first);
	for (const a of theirs) add(a);
	const firstName = first ? bare(first.name) : null;
	const theirNames = new Set([...(first ? [first] : []), ...theirs].map((a) => bare(a.name)));
	const key = (a: RankedArtist, i: number) => ({ a, i, m: by.name(a.name, typed), c: a.channel ? 1 : 0, f: firstName !== null && bare(a.name) === firstName ? 0 : 1, x: 0 });
	// The artist the catalogue put first leads when the typed words name them (they are the card at the top).
	const lead = (r: { f: number; m: number }) => (r.f === 0 && r.m > 0 ? 0 : 1);
	// Fewer other words only tells apart names the typed words are in; the rest keep the order they came in.
	const ranked = out
		.map(key)
		.map((r) => ({ ...r, x: r.m > 0 ? extraWords(r.a.name, typed) : 0 }))
		.sort((p, q) => lead(p) - lead(q) || q.m - p.m || p.c - q.c || p.x - q.x || p.i - q.i);
	const real = ranked.some((r) => !r.a.channel);
	// "Trickfinger, John Frusciante" is songs John Frusciante made with somebody: when he is listed, that is not another
	// artist to show (his page lists those songs). Only a name that is a list with a listed artist in it is left out.
	const listed = new Set(ranked.filter((r) => r.m > 0).map((r) => bare(r.a.name)));
	const withListed = (name: string) => {
		const whole = bare(name);
		if (!name.includes(',') || theirNames.has(whole)) return false; // "Tyler, The Creator" is one artist: the catalogue lists it
		return [...listed].some((one) => one !== whole && ` ${whole} `.includes(` ${one} `));
	};
	return ranked.filter((r) => (!r.a.channel || !real || r.m === 3) && (r.m === 3 || !withListed(r.a.name))).map((r) => r.a);
}

/** The albums to show: the library's, then the catalogue's it does not already have (same title, same artist). */
export function mergeAlbums(mine: SearchAlbum[], theirs: SearchAlbum[]): SearchAlbum[] {
	const seen = new Set(mine.map(albumKey));
	const out = [...mine];
	for (const a of theirs) {
		const key = albumKey(a);
		if (seen.has(key)) continue;
		seen.add(key);
		out.push(a);
	}
	return out;
}

/**
 * The card at the top.
 *  1. The library's artist, then album, whose name is what was typed.
 *  2. What the catalogue puts first, when it is an artist or an album the typed words name ("frusciante" names John
 *     Frusciante). The catalogue has weighed how well known each answer is; the words are checked so a card about something
 *     else is not taken. The library's card of that artist is shown when it has one.
 *  3. With no catalogue to ask (offline, or it did not answer): the library's best-named artist, when the typed words are whole
 *     words of the name and it is not a channel.
 *  Else the first song.
 * `artists` is the list rankArtists made; `catalogue` is null when none was asked or it did not answer. `by`: how the typed
 * words are read against a name (byName unless YouTube Music is the catalogue: then an album is also named by its artist).
 */
export function pickTop(
	typed: string,
	artists: RankedArtist[],
	mineAlbums: SearchAlbum[],
	catalogue: { firstArtist?: SearchArtist | null; firstAlbum?: SearchAlbum | null } | null,
	libraryIs: (a: SearchArtist | SearchAlbum) => boolean,
	by: Matcher = byName
): TopPick {
	const want = bare(typed);
	if (!want) return { kind: 'track' };
	const named = artists.find((a) => libraryIs(a) && bare(a.name) === want);
	if (named) return { kind: 'artist', artist: named };
	const titled = mineAlbums.find((a) => bare(a.title) === want);
	if (titled) return { kind: 'album', album: titled };
	if (catalogue?.firstArtist && by.name(catalogue.firstArtist.name, typed) > 0) {
		const name = bare(catalogue.firstArtist.name);
		return { kind: 'artist', artist: artists.find((a) => bare(a.name) === name) ?? catalogue.firstArtist };
	}
	if (catalogue?.firstAlbum && by.album(catalogue.firstAlbum, typed) > 0) {
		const a = catalogue.firstAlbum;
		const mine = mineAlbums.find((m) => albumKey(m) === albumKey(a));
		return { kind: 'album', album: mine ?? a };
	}
	if (!catalogue) {
		const best = artists.find((a) => !a.channel && by.name(a.name, typed) >= 2);
		if (best) return { kind: 'artist', artist: best };
	}
	return { kind: 'track' };
}

/** Whose song it is, for the artist at the top: 0 theirs, 1 theirs with somebody (or they are named in its title), 2 not theirs. */
function nearness(it: LibraryItem, artist: string): 0 | 1 | 2 {
	const by = bare(it.artist);
	if (by === artist) return 0;
	return ` ${by} `.includes(` ${artist} `) || ` ${fold(it.title)} `.includes(` ${artist} `) ? 1 : 2;
}

/**
 * The songs at the top: merged as mergeTop does, but somebody's upload never comes before a song of the catalogue or of an
 * album. `lesser` says which songs are uploads. The uploads fill what is left of the list.
 * `artist`: when the card at the top is an artist, their own songs come first, then songs they are on, then the rest (each
 * in the order the merge gave).
 */
export function mergeSongs(sections: SearchSection[], lesser: (it: LibraryItem) => boolean, limit = TOP_LIMIT, artist?: string): LibraryItem[] {
	const part = (keep: (it: LibraryItem) => boolean) => sections.map((s) => ({ ...s, items: s.items.filter(keep) }));
	const who = artist ? bare(artist) : '';
	const pool = who ? Math.max(limit, ...sections.map((s) => s.items.length)) * Math.max(1, sections.length) : limit;
	const near = (list: LibraryItem[]) => (who ? [0, 1, 2].flatMap((n) => list.filter((it) => nearness(it, who) === n)) : list);
	const good = near(mergeTop(part((it) => !lesser(it)), pool)).slice(0, limit);
	if (good.length >= limit) return good;
	const have = new Set(good.map((g) => g.key));
	const rest = near(mergeTop(part(lesser), pool)).filter((it) => !have.has(it.key));
	return [...good, ...rest].slice(0, limit);
}
