/**
 * The UI <-> engine boundary, from the Stash web player. The UI never touches audio, storage or the network directly; it talks to
 * these interfaces. On the desktop `app.ts` implements them over the core's local API (`core.ts`): the core owns the library, the
 * queue and the sound.
 */
import type { Readable } from 'svelte/store';
import type { SearchResult } from './sources/search';
import type { Album, Artist, Artwork, Descriptor, Discography, LyricLine, Lyrics, LyricWord, Track } from './sources/contract';
import type { LibraryItem } from './identity';
import { NO_EQ, type AddonChange, type AddonInfo, type CoreEq, type Counts, type EqPatch, type FollowedArtist, type NewRelease, type Replaygain, type Signal, type SmartRules, type Station, type Tier } from './core';

export type { Readable, SearchResult, Counts, Album, Artist, Artwork, Descriptor, Lyrics, LyricLine, LyricWord, Track, LibraryItem, Signal, Station, Tier, CoreEq, EqPatch, FollowedArtist, NewRelease };

/** A queue entry: a library item plus an id for this particular slot (the same song can be queued twice). */
export type QueueItem = LibraryItem & { qid: string };

export type RepeatMode = 'off' | 'all' | 'one';

/** How a list came to be playing ("Your likes", a playlist's name, "Search"...): shown as "Playing from ..." in Up next. */
export type PlayOptions = {
	from?: string;
	/** The library's songs that play with no connection only (Library › Songs, "On this computer"): `offset` counts among them. */
	here?: boolean;
	/** The library's row of the song at `offset`: the list may have moved since it was read, and the core finds it. */
	id?: number;
};

export interface PlayerState {
	current: QueueItem | null;
	/** The place of the song playing in the whole queue; -1 when nothing is loaded. */
	index: number;
	/**
	 * The part of the queue the window holds: the core's queue can be the whole library, so only the songs from `queueStart` on are
	 * read (the one playing and what follows it). `queue[i]` is the song at place `queueStart + i`.
	 */
	queue: QueueItem[];
	/** The place in the whole queue of `queue[0]`. */
	queueStart: number;
	/** How many songs the whole queue has. */
	queueLength: number;
	playing: boolean;
	/** An add-on is being asked where the song plays from. */
	buffering: boolean;
	positionMs: number;
	durationMs: number;
	volume: number;
	shuffle: boolean;
	repeat: RepeatMode;
	/** A short, user-facing message for a toast; null when none. */
	error: string | null;
	/** The library row of the song the message is about, when it is one. */
	errorId?: number | null;
	/** How many times a song could not be played: each is told, the same message twice too. */
	errors?: number;
	/** What the queue is playing from (Up next's "Playing from ..."); null when unknown. */
	from: string | null;
	/** False when the core has no audio engine; `reason` says why. */
	available: boolean;
	reason: string | null;
	/** What the engine reports about the sound between the file and the sound card; null when nothing is loaded. */
	signal: Signal | null;
	/** The bit depth of the file playing, when the library knows it (the engine reports only what it decodes to). */
	sourceBitDepth: number | null;
	/** What the add-on said the stream is, for an add-on's stream. */
	tier: Tier | null;
	/** The add-on the stream comes from, by id. */
	servedBy: string | null;
	/** Stash has the sound card to itself (Settings › Sound). */
	exclusive: boolean;
	/** How loudness is evened out between songs (Settings › Sound). */
	replaygain: Replaygain;
	/** How fast songs play (1 as recorded); the pitch stays. */
	speed: number;
	/** Tuning: the A songs are heard at, in Hz (440 as recorded); the speed stays. */
	tuning: number;
	/** Whether Tuning is offered at all (off for the first PC release): when false the window shows no Tuning. */
	tuningAvailable: boolean;
	/** The equalizer of the output in use (Settings › Sound). */
	eq: CoreEq;
	/** The station growing the queue (a radio, or autoplay), when one is. */
	station: Station | null;
	/**
	 * Tuned in to a session (Sessions, as a listener): its DJ plays, so skip, seek, playing from a list, radio and speed are theirs,
	 * and the player bar says whose. Pause stays this listener's own (`listenHeld`); play again goes back to live.
	 */
	listening?: Listening | null;
	/** Paused by this listener while the session plays on: songs that start meanwhile wait too. */
	listenHeld?: boolean;
	/** The session's song key while the song playing is the one the session loaded (the follower compares it with the room's). */
	listeningKey?: string | null;
}

/** Sessions: the session this player is tuned in to (as a listener), by its station's name and its DJ's. */
export type Listening = { station: string; host: string };

export interface PlayerAPI {
	state: Readable<PlayerState>;
	/** Precise position in ms for the LYRICS animator (not throttled like state.positionMs). */
	now(): number;
	/** Precise playback position in ms for the progress bar and for seeking relative to it. */
	position(): number;
	/** Replaces the queue and plays from `startIndex`. */
	playItems(items: LibraryItem[], startIndex?: number, opts?: PlayOptions): Promise<void>;
	/**
	 * A list's own Play button: the queue is the list. With shuffle on, it starts on a song picked at random (the core keeps a
	 * start it is given first, so starting at the top would always open on the first song).
	 */
	playAll(items: LibraryItem[], opts?: PlayOptions): Promise<void>;
	/** A list's Shuffle button: shuffle on, and the list plays from a song picked at random. */
	shuffleAll(items: LibraryItem[], opts?: PlayOptions): Promise<void>;
	/**
	 * Plays songs known only by their description (a Community post's): the library's own copy, else one found through the add-ons. The
	 * first 100 start the queue, the rest follow in chunks of 100. Answers the queue ids of the songs queued (`q<qid>`, as `QueueItem.qid`),
	 * in order; none when the pick was refused (tuned in to a session) or the core could not find any.
	 */
	playDescribed(items: LibraryItem[], start: number, opts?: PlayOptions): Promise<string[]>;
	/** Replaces the queue with the whole library in title order and plays from row `offset` (the list is too long to hand over song by song). */
	playLibrary(offset: number, opts?: PlayOptions): Promise<void>;
	/** Replaces the queue with these rows of the library, in this order, and plays from `startIndex` (Statistics' lists). */
	playRows(ids: number[], startIndex?: number, opts?: PlayOptions): Promise<void>;
	play(): void;
	pause(): void;
	toggle(): void;
	next(): void;
	prev(): void;
	seek(ms: number): void;
	/** Play the song at queue position `i` (keeps the queue; a hard cut). */
	jumpTo(i: number): void;
	enqueue(items: LibraryItem[], opts?: { next?: boolean }): void;
	removeAt(i: number): void;
	/** Done once the queue has the song at its new place (or the move was refused). */
	move(from: number, to: number): Promise<void>;
	setShuffle(on: boolean): void;
	setRepeat(m: RepeatMode): void;
	setVolume(v: number): void;
	/** Takes the sound card for Stash alone, or gives it back. */
	setExclusive(on: boolean): void;
	setReplaygain(mode: Replaygain): void;
	/** How fast songs play, the pitch kept (0.1 to 4). */
	setSpeed(speed: number): void;
	/** Tuning in Hz, the speed kept (392 to 494; 440 as recorded). */
	setTuning(hz: number): void;
	/** Reads the player's state again now (after something changed it outside these commands). */
	refresh(): void;
	/** Changes the equalizer of the output in use. A change asked for while one is on its way joins the next request, so a
	 * drag sends no more than the core takes. */
	setEq(patch: EqPatch): void;
	/** Held: the song is heard without the equalizer at the same loudness; let go: with it again. */
	compareEq(held: boolean): void;
	/** Saves the bands of the output in use as a look of the listener's own; rejects with the core's words when refused. */
	saveEqLook(name: string): Promise<void>;
	/** Renames a saved look; rejects with the core's words when refused. */
	renameEqLook(id: string, name: string): Promise<void>;
	deleteEqLook(id: string): void;
	/** Turns the equalizer of one output on or off (Settings › Sound's list of outputs). */
	setOutputEq(name: string, on: boolean): void;
	/** The system's dialog to save everything set as an Equalizer APO file: its path, null when none was chosen. */
	exportEq(): Promise<string | null>;
	/** Asks for an equalizer file (the system's own dialog) and puts its correction on the output in use, switched on. False
	 * when none was chosen; rejects with the core's words when the file is refused. */
	eqFromFile(): Promise<boolean>;
	/** Every song of the queue, in order (read from the core a page at a time): what "Save as playlist" keeps. */
	wholeQueue(): Promise<LibraryItem[]>;
	/** Starts a radio: from a song (the song playing plays on, and what follows it is replaced; any other plays now), or
	 * from an artist. Songs like it follow, as they play. */
	startRadio(from: LibraryItem | { artist: string }): Promise<void>;
	/** Whether a radio can start from the song (a library row or an add-on's track). */
	canRadio(item: LibraryItem): boolean;
	/** Stops the station growing the queue: its songs still to come are taken out. True once stopped; a refusal is said,
	 * and answers false. */
	stopRadio(): Promise<boolean>;
	/** Opens the station's seed on Last.fm. */
	openLastfm(): Promise<void>;
	/**
	 * Tunes this player in to a session, or out of it (null: what plays stays, paused, as this player's own). While tuned in, only
	 * the follow* calls change the song or its position (lib/sessions/follow.ts calls them); the window's own are refused, said why.
	 */
	setListening(l: Listening | null): void;
	/** The session's song, at its position; it starts only if `autoplay` and this listener hasn't paused. Only while listening. */
	followLoad(item: LibraryItem, positionMs: number, autoplay: boolean): Promise<void>;
	/** The session's position (a correction, or the DJ's seek). Only while listening. */
	followSeek(ms: number): void;
	/** The session plays: so does this player, unless this listener paused. Only while listening. */
	followPlay(): void;
	/** The session paused (this listener's own pause stays theirs). Only while listening. */
	followPause(): void;
}

export interface SearchAPI {
	/**
	 * Per-source sections ("Your library", then each add-on) plus a merged "Top results"; `failed` lists add-ons that did not answer.
	 * The library answers at once and an add-on can take seconds: `onLibrary` is handed the library's part as soon as it is there
	 * (only when add-ons are still being asked); and again YouTube Music's answer, when it comes before its "Albums" filter's
	 * (whose albums the last answer adds).
	 */
	search(q: string, opts?: { signal?: AbortSignal; onLibrary?: (r: SearchResult) => void }): Promise<SearchResult>;
}

/** Album and artist pages. On the desktop only the library has them (`sourceId` 'library'). */
export interface BrowseAPI {
	album(sourceId: string, id: string): Promise<Album>;
	artist(sourceId: string, id: string): Promise<Artist>;
	/** All of an artist's albums, or singles and EPs, when their page has more than it shows (`Artist.more`). */
	discography(sourceId: string, id: string, kind: 'albums' | 'singles'): Promise<Discography>;
	/** The catalogue's page for an artist of the library (YouTube Music's artist of that name, else a Mornye extension's that keeps a catalogue), with the source it came from; null when there is none to ask or none of that name. */
	catalogueArtist(name: string): Promise<(Artist & { sourceId: string }) | null>;
}

export type Playlist = {
	/** The core's numeric id, as a string. */
	id: string;
	name: string;
	items: LibraryItem[];
	createdAt: number;
	updatedAt: number;
	/** A shared mix this playlist follows: its songs are not edited here. */
	followed?: boolean;
	/** A YouTube Music playlist it follows (its id, "VL…"), and when that was last read: its songs are that list's. */
	followsTube?: string;
	followsCheckedAt?: number;
	/** A smart playlist's rules: it fills itself, and its songs are not edited by hand. */
	rules?: SmartRules;
	/** Kept on this computer (its songs are saved, and so are songs added later). */
	download?: boolean;
	/** The folder it is in (`PlaylistFolder`). */
	folder?: number;
	/** The id it had where it was brought in from ("spotify-37i9…", "youtube-RD…", "stash-mix-…"), as the core keeps it. */
	external?: string;
	/** Its own cover (an address the window loads), shown in place of the mosaic of its songs' covers. */
	cover?: string;
};

/** A folder of playlists: this computer's own grouping (the phone and the web player have none). */
export type PlaylistFolder = { id: number; name: string; collapsed: boolean };

/**
 * A play that counted. `playedAt` is when the play STARTED (epoch ms). `origin`: the name of the device of the listener's Stash it
 * was played on, for a play mirrored from another device (it shows in History and Home's "Recently played", and nowhere that reads
 * this computer's own plays).
 */
export type HistoryEntry = { item: LibraryItem; playedAt: number; origin?: string };

export interface LibraryAPI {
	likes: Readable<LibraryItem[]>;
	playlists: Readable<Playlist[]>;
	history: Readable<HistoryEntry[]>;
	/** How much the library holds; null until the core has answered. */
	counts: Readable<Counts | null>;
	/** The likes, the playlists and the history have been read once. */
	loaded: Readable<boolean>;
	/** Goes up when the library changed under the lists (an import, a scan): a list that reads its own pages reads them again. */
	changed: Readable<number>;
	like(item: LibraryItem): Promise<void>;
	unlike(item: LibraryItem): Promise<void>;
	createPlaylist(name: string): Promise<Playlist>;
	/** Follows a YouTube Music playlist (or reads it again): a playlist of yours whose songs are that list's, kept up to date. */
	followTube(id: string): Promise<Playlist>;
	/** Brings a pasted link into the library; answers the playlist it became (none for a song), its songs and how many went on the downloads list. */
	addLink(text: string, download: boolean): Promise<{ playlist: string | null; name: string; songs: number; queued: number }>;
	/** The artists the listener follows, by name. */
	followed: Readable<FollowedArtist[]>;
	/** Records by followed artists that came out lately, the newest first (Home's "New releases"). */
	releases: Readable<NewRelease[]>;
	/** Follows an artist of a source's (`art`: their picture as the source gave it): their new records come to Home. */
	followArtist(sourceId: string, id: string, name: string, art?: string | null): Promise<void>;
	unfollowArtist(sourceId: string, id: string): Promise<void>;
	/** A playlist that fills itself by `rules`. */
	createSmartPlaylist(name: string, rules: SmartRules): Promise<Playlist>;
	setPlaylistRules(id: string, rules: SmartRules): Promise<void>;
	renamePlaylist(id: string, name: string): Promise<void>;
	/** Gives a playlist its own cover (`jpeg`: the picture's bytes in base64, 512 px at quality 85), or takes it away (null). */
	setPlaylistCover(id: string, jpeg: string | null): Promise<void>;
	deletePlaylist(id: string): Promise<void>;
	addToPlaylist(id: string, items: LibraryItem[]): Promise<void>;
	/** Puts songs found elsewhere (an album of YouTube Music's, of an extension's) in the library: they are its songs from then on. */
	keepSongs(items: LibraryItem[]): Promise<void>;
	/** Takes songs out of the library (those in a playlist, and files of the music folders, stay). Answers the words to say. */
	removeSongs(items: LibraryItem[]): Promise<string>;
	/** Writes what a lookup found for those songs into their files, and reads the lists again. */
	fillTags(ids: number[]): Promise<{ written: number; skipped: number; failed: [number, string][] }>;
	/** Writes tags into those songs' files, and reads the lists again. */
	editTags(ids: number[], set: Record<string, string>): Promise<{ written: number; skipped: number; failed: [number, string][] }>;
	/** The library's rows for these songs (a song shown as a source's is looked up by that source's name for it). */
	songRows(items: LibraryItem[]): Promise<number[]>;
	/** Deletes songs for good, as the listener agreed to in the question: out of their playlists, files to the bin. */
	deleteSongs(what: { ids: number[] } | { artist: number }, opts: { playlists?: boolean; files?: boolean }): Promise<{ removed: number; in_playlists: number; in_folders: number }>;
	/** How many of `items` (all from `sourceId`) the library has. */
	countKept(sourceId: string, items: LibraryItem[]): Promise<number>;
	removeFromPlaylist(id: string, index: number): Promise<void>;
	/** Moves the song at `from` to position `to` (both in range; otherwise ignored). */
	moveInPlaylist(id: string, from: number, to: number): Promise<void>;
	/** Takes several songs out of a playlist at once, each by its place and the song there. False when the playlist
	 * changed since they were picked: then nothing is taken out. */
	removeFromPlaylistAt(id: string, picks: { index: number; item: LibraryItem }[]): Promise<boolean>;
	/** The listener's playlist folders, in their order. */
	folders: Readable<PlaylistFolder[]>;
	/** A new folder, after the others (with `playlist`, that playlist goes in it). Answers its id. */
	createFolder(name: string, playlist?: string): Promise<number>;
	renameFolder(id: number, name: string): Promise<void>;
	/** Deletes a folder: its playlists stay, out of any folder. */
	deleteFolder(id: number): Promise<void>;
	/** Folds a folder shut (its playlists are not listed under it in the sidebar), or opens it. */
	foldFolder(id: number, collapsed: boolean): Promise<void>;
	/** Puts a playlist in a folder, or (null) takes it out of any. */
	moveToFolder(playlist: string, folder: number | null): Promise<void>;
	/** Reads the counts, the likes, the playlists and the history again (an import or a scan changed the library under them). */
	reload(): Promise<void>;
}

export interface LyricsAPI {
	forTrack(item: QueueItem): Promise<Lyrics | null>;
}

/** An add-on the listener added, as Settings lists it. Its link is never part of it. */
export type SourceStatus = AddonInfo;

/** The listener's add-ons: where music beyond their own files comes from. The order is theirs: the first is asked first. */
export interface SourcesAPI {
	status: Readable<SourceStatus[]>;
	/** Reads the list again. */
	reload(): Promise<void>;
	/** Adds the add-on at `link` (the address of its manifest). Rejects with the core's words when it is refused. */
	add(link: string): Promise<void>;
	/** Adds Stash's own Tidal, which Settings offers when this build has it. Rejects with the core's words. */
	addTidal(): Promise<void>;
	remove(id: string): Promise<void>;
	setEnabled(id: string, on: boolean): Promise<void>;
	/** The add-ons' ids in the order they are asked. */
	order(ids: string[]): Promise<void>;
	/** Asks the add-on's link for a new version: what changed (none: it is up to date) and the version it gives. */
	check(id: string): Promise<{ changes: AddonChange[]; version: string; token: string | null }>;
	/** Takes the new version `check` offered: `token` is the one it came with, so what is taken is what was shown. */
	update(id: string, token: string): Promise<void>;
}

export interface AppAPI {
	player: PlayerAPI;
	search: SearchAPI;
	browse: BrowseAPI;
	library: LibraryAPI;
	lyrics: LyricsAPI;
	sources: SourcesAPI;
}

export const INITIAL_PLAYER_STATE: PlayerState = {
	current: null,
	index: -1,
	queue: [],
	queueStart: 0,
	queueLength: 0,
	playing: false,
	buffering: false,
	positionMs: 0,
	durationMs: 0,
	volume: 1,
	shuffle: false,
	repeat: 'off',
	error: null,
	from: null,
	available: true,
	reason: null,
	signal: null,
	sourceBitDepth: null,
	tier: null,
	servedBy: null,
	exclusive: false,
	replaygain: 'off',
	speed: 1,
	tuning: 440,
	tuningAvailable: false,
	eq: NO_EQ,
	station: null,
	listening: null,
	listenHeld: false,
	listeningKey: null
};
