/**
 * "Go to album" for a song that doesn't know its album's page: one brought in from another service or the phone comes as its words
 * (title, artist, perhaps the album's name), a file may have no album tag, and an add-on may name an album without an id for it. The page is looked up when it is
 * asked for: the search's album of that name by that artist, else the album one of the search's songs is on, when it is that very
 * song. Never a guess: no such album, or no answer in time, is null, and the caller searches for the words instead.
 */
import { fold, sameSong, type BrowseLink } from '../identity';
import { primaryArtist } from './artist-jump';

export type AlbumSong = { title: string; artist: string; album?: string; isrc?: string };
/** What a search answers, as far as this needs it: its albums, and its songs with the album page each knows. */
export type AlbumsFound = {
	albums: { sourceId: string; id: string; title: string; artist: string }[];
	songs: (AlbumSong & { page: BrowseLink | null })[];
};

/** How long a click waits for the lookup (two searches at most) before it settles for the search page. */
export const ALBUM_WAIT_MS = 6_000;

const EXTRA = /\s*(?:[([][^)\]]*[)\]]|-\s*(?:single|ep|deluxe|remastered)(?:\s+(?:edition|version))?)\s*$/i;
/** An album's name without what services add to it: "Blonde (Deluxe Edition)" and "Blonde - Single" are "blonde". */
function bare(album: string): string {
	let out = album;
	for (let next = out.replace(EXTRA, ''); next.trim() && next !== out; next = out.replace(EXTRA, '')) out = next;
	return fold(out) || fold(album);
}
const VARIOUS = /^various( artists)?$/;

/** What to search for when no page is found: the album and its artist, or the song when it names no album. */
export const albumQuery = (s: AlbumSong): string => `${primaryArtist(s.artist)} ${s.album?.trim() || s.title}`.trim();

export async function albumPage(song: AlbumSong, search: (q: string) => Promise<AlbumsFound>, waitMs = ALBUM_WAIT_MS): Promise<BrowseLink | null> {
	const by = fold(primaryArtist(song.artist));
	const album = song.album?.trim();
	if (!by || !(album || song.title.trim())) return null;
	const ask = (q: string) => search(q).catch((): AlbumsFound => ({ albums: [], songs: [] }));
	const theirs = (artist: string) => fold(primaryArtist(artist)) === by || fold(artist) === fold(song.artist);

	const look = async (): Promise<BrowseLink | null> => {
		if (album) {
			const r = await ask(albumQuery(song));
			const ours = r.albums.filter((a) => theirs(a.artist) || VARIOUS.test(fold(a.artist)));
			// the name as written first, so a deluxe edition that was asked for by name isn't answered with the plain one
			const hit = ours.find((a) => fold(a.title) === fold(album)) ?? ours.find((a) => theirs(a.artist) && bare(a.title) === bare(album));
			if (hit) return { sourceId: hit.sourceId, id: hit.id };
			const on = r.songs.find((s) => s.page && s.album && theirs(s.artist) && bare(s.album) === bare(album));
			if (on) return on.page;
		}
		const r = await ask(`${primaryArtist(song.artist)} ${song.title}`.trim());
		const same = r.songs.filter((s) => s.page && (sameSong(s, song) || (fold(s.title) === fold(song.title) && theirs(s.artist))));
		// an album's name is known: only a page of that album will do (the song may be on a compilation too)
		return (album ? same.find((s) => s.album && bare(s.album) === bare(album)) : same[0])?.page ?? null;
	};
	return Promise.race([look(), new Promise<null>((r) => setTimeout(() => r(null), waitMs))]);
}
