/**
 * The types the UI shares with whatever finds and plays music, from the Stash web player's source contract. Only the types: on the
 * desktop the core talks to the add-ons, so the validators and the source runtime are not here.
 */

export type Artwork = { url: string; width?: number; height?: number };

export type Track = {
	id: string;
	title: string;
	artist: string;
	album?: string;
	/** Opaque id the same source's `album` route understands, when it has one. */
	albumId?: string;
	/** Opaque id the same source's `artist` route understands, when it has one. */
	artistId?: string;
	durationMs?: number;
	isrc?: string;
	explicit?: boolean;
	artwork?: Artwork[];
	/** Its place on an album page: its number on its disc, and its disc (both from 1), when the source numbers them. */
	trackNumber?: number;
	volumeNumber?: number;
};

/** `kind`: what the page calls it (an album unless said otherwise; a playlist's `artist` is who made it). */
export type Album = {
	id: string;
	title: string;
	artist: string;
	year?: number;
	artwork?: Artwork[];
	tracks: Track[];
	kind?: 'album' | 'single' | 'playlist';
	/** A playlist longer than was read. */
	more?: boolean;
	/** How many discs the album has (the page heads each disc when there are several), and how many songs the source counts. */
	volumeCount?: number;
	trackCount?: number;
	/** False when `tracks` holds only the first songs of the album. */
	complete?: boolean;
};
export type ArtistAlbum = { id: string; title: string; year?: number; artwork?: Artwork[]; trackCount?: number };
/** `withOthers`: songs credited to the artist together with others ("A & B", "B feat. A"). */
export type Artist = {
	id: string;
	name: string;
	artwork?: Artwork[];
	topTracks: Track[];
	albums: ArtistAlbum[];
	withOthers?: Track[];
	/** Singles and EPs, when the source tells them from albums; and artists their listeners also play. */
	singles?: ArtistAlbum[];
	related?: { id: string; name: string; artwork?: Artwork[]; listenersText?: string }[];
	/** Their audience as the source words it ("65.9M monthly audience"), a wide header picture, and their biography. */
	listenersText?: string;
	banner?: Artwork[];
	bio?: ArtistBio;
	/** More than the page shows: all their albums, all their singles and EPs (`BrowseAPI.discography`), and a playlist of all their songs (its id). */
	more?: { albums?: boolean; singles?: boolean; songs?: string };
};
/** All of an artist's albums, or all their singles and EPs. `whole`: false when the source gave only part of the list. */
/** A short biography: plain text (paragraphs split by a blank line), and its credit, shown with it wherever it is shown. */
export type ArtistBio = { text: string; credit?: string; creditUrl?: string };
export type Discography = { id: string; name: string; kind: 'albums' | 'singles'; albums: ArtistAlbum[]; whole: boolean };

export type Descriptor = { title: string; artist: string; album?: string; durationMs?: number; isrc?: string };

export type LyricWord = { startMs: number; endMs?: number; text: string };
export type LyricLine = { startMs: number; endMs?: number; text: string; words?: LyricWord[] };
export type Lyrics = { synced?: LyricLine[]; plain?: string };
