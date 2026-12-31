/**
 * Going to a song's artist or album: straight there when the song knows the page, else to the page a search finds for its words
 * (artist-jump.ts, album-jump.ts), else to a search for them. The song menu and the names in the player go this way.
 */
import { goto } from '$app/navigation';
import { browse, searchApi } from '../app';
import { albumHref, albumLink, artistHref, artistLink, type BrowseLink, type LibraryItem } from '../identity';
import { albumPage, albumQuery, type AlbumLookup } from './album-jump';
import { artistPage } from './artist-jump';
import { ui } from './state.svelte';

type Song = Pick<LibraryItem, 'title' | 'artist' | 'album' | 'isrc' | 'durationMs' | 'artistRefs' | 'albumRefs'>;
const searchHref = (q: string) => `/search?q=${encodeURIComponent(q)}`;

/** Where the artist's name points before anything is looked up (a middle click, a new tab). */
export const artistTo = (s: Pick<Song, 'artist' | 'artistRefs'>): string => {
	const l = artistLink(s);
	return l ? artistHref(l) : searchHref(s.artist);
};
export const albumTo = (s: Song): string => {
	const l = albumLink(s);
	return l ? albumHref(l) : searchHref(albumQuery(s));
};

/** Longer than this, a lookup says that it is looking. */
const SAY_AFTER_MS = 500;
let last = 0;
/** Looks a page up and goes there, or to `otherwise`; a listener who has gone somewhere else meanwhile, or asked for another page, is left where they are. */
async function lookUp(find: () => Promise<BrowseLink | null>, href: (l: BrowseLink) => string, otherwise: string, what: string): Promise<void> {
	const mine = ++last;
	const at = location.href;
	const say = setTimeout(() => ui.toastWhile(`Finding ${what}…`), SAY_AFTER_MS);
	const to = await find().catch(() => null);
	clearTimeout(say);
	if (mine !== last) return; // another page was asked for since: its lookup says so
	if (location.href === at) await goto(to ? href(to) : otherwise);
	ui.waited();
}

const lookup: AlbumLookup = {
	search: async (q) => {
		const r = await searchApi.search(q);
		// the catalogue's own page of an album the library has a few songs of, too: a search shows only the library's
		const albums = [...r.albums, ...(r.catalogueAlbums ?? []).filter((a) => !r.albums.includes(a))];
		return { albums, songs: r.bySource.flatMap((s) => s.items.map((i) => ({ title: i.title, artist: i.artist, album: i.album, isrc: i.isrc, durationMs: i.durationMs, page: albumLink(i) }))) };
	},
	songsOn: async (l) => (await browse.album(l.sourceId, l.id)).tracks
};

/** To the artist's page. A bottom sheet over the page (Up next under compact Now playing) gets out of the way. */
export function goToArtist(s: Pick<Song, 'artist' | 'artistRefs'>): Promise<void> {
	ui.sheet = false;
	if (artistLink(s)) return goto(artistTo(s));
	return lookUp(() => artistPage(s.artist, (q) => searchApi.search(q)), artistHref, artistTo(s), s.artist);
}
/** To the page of the album the song is on. */
export function goToAlbum(s: Song): Promise<void> {
	ui.sheet = false;
	if (albumLink(s)) return goto(albumTo(s));
	return lookUp(() => albumPage(s, lookup), albumHref, albumTo(s), s.album?.trim() || 'the album');
}
