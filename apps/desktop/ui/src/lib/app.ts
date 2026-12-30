/**
 * The one place the UI gets its APIs from:  import { player, library } from '$lib/app'.
 *
 * On the desktop these are the web player's UI boundary (`api.ts`) put on top of the core's local API (`core.ts`). The core owns the
 * library, the queue and the sound; this module asks it, maps what it says to what the UI shows, and tells it what the listener did.
 * Nothing here plays audio or stores anything.
 */
import { loadMixes } from './desktop/mixes.svelte';
import { hearted } from './desktop/liked-origins';
import { get, writable, type Readable } from 'svelte/store';
import * as core from './core';
import { playlistKey, playlistOrder } from './desktop/playlist-order';
import { Refused, said } from './core';
import { sessionActive } from './sessions/active';
import { mergePatch } from './ui/eq/curve';
import {
	INITIAL_PLAYER_STATE,
	type Album,
	type AppAPI,
	type Artwork,
	type Artist,
	type BrowseAPI,
	type Counts,
	type HistoryEntry,
	type LibraryAPI,
	type LibraryItem,
	type Listening,
	type LyricsAPI,
	type PlayerAPI,
	type PlayerState,
	type Playlist,
	type PlaylistFolder,
	type QueueItem,
	type SearchAPI,
	type SourcesAPI,
	type SourceStatus,
	type Track
} from './api';
import { albumHref, artistHref, descriptorKey, fold, LIB_REF, LIBRARY_SOURCE, sameSong, toLibraryItem } from './identity';
import type { Descriptor } from './sources/contract';
import { emptySearch, inTime, type SearchAlbum, type SearchArtist, type SearchPlaylist, type SearchResult, type SearchSection } from './sources/search';
import { byName, byWords, channelArtist, mergeAlbums, mergeSongs, mergeTubeAlbums, nameMatch, pickTop, rankAlbums, rankArtists, rankSongs, uploadRow, type RankedArtist } from './sources/rank';

const ro = <T>(s: Readable<T>): Readable<T> => ({ subscribe: s.subscribe });

// ------------------------------------------------------------------------------------------------ what went wrong, in words

const problemStore = writable<{ text: string; n: number } | null>(null);
let problemCount = 0;
/** Something the listener asked for was refused or could not be done: the words to show (the shell toasts them). */
export const problems: Readable<{ text: string; n: number } | null> = ro(problemStore);
function report(e: unknown): void {
	const text = said(e);
	problemStore.set({ text: /[.!?]$/.test(text) ? text : `${text}.`, n: ++problemCount });
}

// ------------------------------------------------------------------------------------------------ songs

const descriptorOf = (title: string, artist: string, album: string | null | undefined, durationMs: number | null | undefined, isrc?: string | null): Descriptor => {
	const d: Descriptor = { title, artist };
	if (album) d.album = album;
	if (durationMs) d.durationMs = durationMs;
	if (isrc) d.isrc = isrc;
	return d;
};

/**
 * Songs of the library this window has seen, by row id: the player and the queue name a song only by its row, title and artist, so
 * its album and artist pages and its bit depth come from here when the window has met the song before. Bounded (the oldest go first).
 */
const SEEN_MAX = 20_000;
const seen = new Map<number, { item: LibraryItem; bitDepth: number | null }>();
function remember(id: number, item: LibraryItem, bitDepth: number | null): void {
	seen.delete(id);
	seen.set(id, { item, bitDepth });
	if (seen.size > SEEN_MAX) seen.delete(seen.keys().next().value as number);
}

const fromRow = new WeakMap<core.TrackRow, LibraryItem>();

/** A row of the library as the UI's song: `refs.lib` is its row id; its album and artist pages are the library's own. */
export function itemOfRow(r: core.TrackRow): LibraryItem {
	const had = fromRow.get(r);
	if (had) return had;
	const d = descriptorOf(r.title, r.artist, r.album, r.duration_ms, r.isrc);
	const item: LibraryItem = { ...d, key: descriptorKey(d), refs: { [LIB_REF]: String(r.id) }, addedAt: r.added_at_ms ?? 0 };
	const art = core.artUrl(r.art);
	if (art) item.artwork = [{ url: art }];
	if (r.album_id !== null && r.album_id !== undefined) item.albumRefs = { [LIBRARY_SOURCE]: String(r.album_id) };
	if (r.artist_id !== null && r.artist_id !== undefined) item.artistRefs = { [LIBRARY_SOURCE]: String(r.artist_id) };
	if (r.here === false) item.here = false;
	if (r.origin === 'file') item.saved = true;
	if (r.blocked) item.blocked = r.blocked;
	if (r.liked_on) item.likedOn = r.liked_on;
	fromRow.set(r, item);
	remember(r.id, item, r.bit_depth ?? null);
	return item;
}

/** A track an add-on found: `refs[<add-on id>]` is the add-on's id for it. No album or artist page (add-ons have none here). */
function itemOfFound(addon: string, t: core.FoundTrack): LibraryItem {
	const d = descriptorOf(t.title, t.artist, t.album, t.duration_ms);
	const item: LibraryItem = { ...d, key: descriptorKey(d), refs: { [addon]: t.id }, addedAt: 0, here: false };
	const art = core.artUrl(t.art);
	if (art) item.artwork = [{ url: art }];
	return item;
}

/** A play on another device: the library's row when it has the song, else the song as described (found by its words, or by
 * the source it named). */
function itemOfMirrored(m: core.MirroredRow): LibraryItem {
	if (m.row) return itemOfRow(m.row);
	const t = { id: m.ref ?? '', title: m.title, artist: m.artist, album: m.album, duration_ms: m.durationMs, art: m.art, explicit: false, max_tier: null };
	if (m.source && m.ref) return itemOfFound(m.source, t);
	const d = descriptorOf(m.title, m.artist, m.album, m.durationMs);
	const item: LibraryItem = { ...d, key: descriptorKey(d), refs: {}, addedAt: 0, here: false };
	const art = core.artUrl(m.art);
	if (art) item.artwork = [{ url: art }];
	return item;
}

/** Stash is offline: it plays only what is on this computer, and asks no add-on (the core keeps it from one run to the next). */
export const offline = writable(false);
/** How Stash runs (chosen on first opening, Settings changes it): undefined until read, null until chosen. */
export const mode = writable<core.Mode | null | undefined>(undefined);
/** Chooses how Stash runs. Local files only is offline for good; everything is back online. */
export async function setMode(next: core.Mode): Promise<void> {
	const now = await core.setMode(next);
	mode.set(now.mode);
	offline.set(now.offline);
}
/** Reads whether Stash is offline. */
export async function readOffline(): Promise<void> {
	try {
		const now = await core.running();
		offline.set(now.offline);
		mode.set(now.mode);
	} catch {
		/* the core is not answering: as it was */
	}
}
/** Goes offline, or back online. */
export async function goOffline(on: boolean): Promise<void> {
	offline.set(await core.setOffline(on));
}

/** What the listener chose not to play since the lists were read, by the library's row: the rows' own word is older. */
export const blockedNow = writable(new Map<number, 'song' | 'artist' | null>());
/** Chooses not to play a song (`kind` "song": every copy of its words) or every song of its artist, or (`on` false) to
 * play it again. The rows it covers are marked at once; answers every song and artist chosen not to be played. */
export async function notPlayed(kind: 'song' | 'artist', item: { title: string; artist: string }, on: boolean, key?: string): Promise<core.Blocked[]> {
	// Played again by the key it is kept under, when it is known (Settings › Not played): what was kept of its words may be shorter.
	const said = await core.setBlocked(
		!on && key ? { kind, key, blocked: false } : { kind, title: kind === 'song' ? item.title : undefined, artist: item.artist, blocked: on }
	);
	return tookBlocks(said);
}
/** Chooses not to play several songs (each by its words: every copy of it), or to play them again, in one go. */
export async function notPlayedSongs(items: { title: string; artist: string }[], on: boolean): Promise<core.Blocked[]> {
	return tookBlocks(await core.setBlocked({ kind: 'song', songs: items.map((i) => ({ title: i.title, artist: i.artist })), blocked: on }));
}
/** Takes in the core's answer to a choice not to play: the rows it covers are marked at once. */
function tookBlocks(said: core.BlockedAnswer): core.Blocked[] {
	if (said.songs?.length) {
		blockedNow.update((now) => {
			const next = new Map(now);
			for (const s of said.songs!) next.set(s.id, s.blocked);
			return next;
		});
	}
	// The change the core counted is this window's own: its rows are marked already.
	if (said.edits !== undefined && edits !== null && said.edits === edits + 1) edits = said.edits;
	return said.rows;
}
/** Whether, and how, the listener chose not to play a song: its row's word, or a choice made since. */
export function blockedOf(item: Pick<LibraryItem, 'refs' | 'blocked'>, now: Map<number, 'song' | 'artist' | null>): 'song' | 'artist' | undefined {
	const id = libIdOf(item);
	if (id !== null && now.has(id)) return now.get(id) ?? undefined;
	return item.blocked;
}

/** The liked songs are kept on this computer (a playlist says so itself, as `download`). Read with the counts. */
export const likedKept = writable(false);
/** Takes in the library's counts, and whether the liked songs are kept on this computer when they say. */
function setCounts(c: core.Counts): void {
	counts.set(c);
	if (typeof c.liked_kept === 'boolean') likedKept.set(c.liked_kept);
}
/** A list was kept on this computer, or let go, from this window: its mark changes here, and the change the core counted
 * is this window's own (nothing is read again for it). */
export function keptFlipped(list: string, on: boolean, now?: number): void {
	if (list === 'liked') likedKept.set(on);
	else playlists.update((all) => all.map((p) => (p.id === list ? { ...p, download: on || undefined } : p)));
	if (now !== undefined && (edits === null || now === edits + 1)) edits = now;
}

type Queued = Pick<core.QueueRow, 'id' | 'title' | 'artist' | 'album' | 'art' | 'duration_ms' | 'addon' | 'qid' | 'here'>;

/** A song as the player or the queue names it. */
function itemOfQueued(q: Queued): LibraryItem {
	if (q.id !== null) {
		const known = seen.get(q.id);
		// The queue's word on whether the song is on this computer is newer than the copy this window has (songs are
		// saved in the background).
		if (known) {
			const away = q.here === false;
			// A cover found since this window read the song (a link's songs get theirs in the background).
			const art = known.item.artwork?.length ? undefined : core.artUrl(q.art);
			if ((known.item.here === false) === away && !art) return known.item;
			const item = { ...known.item };
			if (away) item.here = false;
			else delete item.here;
			if (art) item.artwork = [{ url: art }];
			return item;
		}
	}
	const d = descriptorOf(q.title, q.artist, q.album, q.duration_ms);
	const refs: Record<string, string> = {};
	if (q.id !== null) refs[LIB_REF] = String(q.id);
	if (q.addon && q.addon.addon !== LIB_REF) refs[q.addon.addon] = q.addon.track;
	const item: LibraryItem = { ...d, key: descriptorKey(d), refs, addedAt: 0 };
	if (q.here === false) item.here = false;
	const art = core.artUrl(q.art);
	if (art) item.artwork = [{ url: art }];
	return item;
}

/** The library's row of a song, when it is one. */
const libIdOf = (item: Pick<LibraryItem, 'refs'>): number | null => {
	const v = item.refs?.[LIB_REF];
	return v !== undefined && /^\d+$/.test(v) ? Number(v) : null;
};

/** The add-on (and its id for the track) of a song that is no row of the library: its first ref. */
function addonRefOf(item: LibraryItem): { addon: string; track: core.KeptTrack } | null {
	const e = Object.entries(item.refs ?? {}).find(([k]) => k !== LIB_REF);
	if (!e) return null;
	return { addon: e[0], track: { id: e[1], title: item.title, artist: item.artist, album: item.album ?? null, duration_ms: item.durationMs ?? null } };
}

/** How the player is told to play a song: by its row, else as its add-on's track. Null for a song that is neither. */
function entryOf(item: LibraryItem): core.PlayEntry | null {
	const id = libIdOf(item);
	if (id !== null) return { id };
	const a = addonRefOf(item);
	if (!a) return null;
	// The cover as the add-on named it: the core keeps that, and makes the window's way to it again.
	const art = core.rawArt(item.artwork?.[0]?.url);
	return { addon: a.addon, track: art ? { ...a.track, art } : a.track };
}

/** Whether the player can be handed the song as History hands it (`player.playItems`): a row of the library, or an add-on's track.
 * Another device's play kept only by its description is neither: History's tap passes over it, and Home leaves it out. */
export const playable = (item: LibraryItem): boolean => entryOf(item) !== null;

/** A song neither the library's nor an add-on's (a session's song, a listener's request): told to the core by what it is. */
function describedOf(item: LibraryItem): core.DescribedSong {
	const song: core.DescribedSong = { title: item.title, artist: item.artist };
	if (item.album) song.album = item.album;
	if (item.isrc) song.isrc = item.isrc;
	if (item.durationMs) song.duration_ms = Math.round(item.durationMs);
	const yt = item.refs?.[core.YOUTUBE];
	if (yt) song.youtube = yt;
	const art = item.artwork?.[0]?.url;
	if (art && art.startsWith('https://')) song.art = art;
	return song;
}

const trackOfRow = (r: core.TrackRow): Track => {
	itemOfRow(r); // remembered, so the player knows the song's pages and bit depth
	const t: Track = { id: String(r.id), title: r.title, artist: r.artist };
	if (r.album) t.album = r.album;
	if (r.album_id !== null && r.album_id !== undefined) t.albumId = String(r.album_id);
	if (r.artist_id !== null && r.artist_id !== undefined) t.artistId = String(r.artist_id);
	if (r.duration_ms) t.durationMs = r.duration_ms;
	if (r.isrc) t.isrc = r.isrc;
	const art = core.artUrl(r.art);
	if (art) t.artwork = [{ url: art }];
	return t;
};

const PAGE = 500;
/** Every row of a list the core hands out in pages. */
async function allPages<T>(page: (offset: number, limit: number) => Promise<T[]>, max = Infinity): Promise<T[]> {
	const out: T[] = [];
	for (let offset = 0; offset < max; offset += PAGE) {
		const rows = await page(offset, PAGE);
		out.push(...rows);
		if (rows.length < PAGE) break;
	}
	return out;
}

// ------------------------------------------------------------------------------------------------ the player

/** How many songs after the one playing the window holds (the core's queue can be the whole library). */
const QUEUE_AHEAD = 200;
/** The window is read again when fewer than this many of the songs it holds are still to come (and the queue has more). */
const QUEUE_LOW = 50;

let heard: core.CorePlayer = core.IDLE;
let heardAt = 0;
let state: PlayerState = { ...INITIAL_PLAYER_STATE };
const playerState = writable<PlayerState>(state);

/** The part of the queue the window holds, and what it was read for. */
let held: { version: number; len: number; start: number; items: QueueItem[] } = { version: -1, len: -1, start: 0, items: [] };
let queueAsk = 0;

const identity = (t: Queued) => (t.id !== null ? `l${t.id}` : t.addon ? `a${t.addon.addon}:${t.addon.track}` : `t${t.title}|${t.artist}`);
/** The id of a place in the queue: the core's own when it gives one (it stays with the song when the queue is reordered), else the place and the song. */
const qidOf = (place: number, t: Queued) => (t.qid !== undefined && t.qid !== null ? `q${t.qid}` : `${place}:${identity(t)}`);

/** The volume the listener is setting: the core's own number follows a moment later, and an older answer must not move the slider back. */
let volumeHeld: { v: number; until: number } | null = null;

function position(): number {
	if (heard.status !== 'playing') return heard.position_ms;
	const p = heard.position_ms + (performance.now() - heardAt);
	return heard.duration_ms > 0 ? Math.min(heard.duration_ms, p) : p;
}

function publish(next: PlayerState): void {
	state = next;
	playerState.set(next);
}

// ------------------------------------------------------------------------------------------------ Sessions: tuned in, the DJ plays

/** Tuned in to a session (lib/sessions/): its station and DJ; null when not. */
let listening: Listening | null = null;
/** Paused by this listener while the session plays on. */
let listenHeld = false;
/** The session's song as the window loaded it (followLoad): its key, and the queue entry the core gave it. */
let roomSong: { key: string; qid: string | null } | null = null;
/** What the follower last asked of the player (play or pause): a pause it didn't ask for is the listener's own. */
let followWant: 'play' | 'pause' | null = null;
/** The room's latest song load: an older one still waiting is dropped (the latest wins). */
let loadSeq = 0;
/** The room's song key while the song playing is the one followLoad loaded (the library's copy can be worded differently). */
const listeningKeyOf = (current: QueueItem | null): string | null =>
	listening && roomSong && roomSong.qid !== null && current && current.qid === roomSong.qid ? roomSong.key : null;

/** The window's own move while tuned in: the session's DJ has it. Says so, and refuses. */
function refusedWhileListening(what: 'skip' | 'pick' | 'queue' | 'speed'): boolean {
	const l = listening;
	if (!l) return false;
	const text =
		what === 'skip'
			? `${l.host} is playing: skip and seek are theirs.`
			: what === 'speed'
				? 'A session plays at its own speed.'
				: what === 'queue'
					? `The queue is ${l.host}'s: request a song instead.`
					: `You're in ${l.station}: request a song instead.`;
	problemStore.set({ text, n: ++problemCount });
	return true;
}

const same = (a: unknown, b: unknown) => a === b || JSON.stringify(a) === JSON.stringify(b);

/** Takes in what the core says the player is doing. Things that did not change keep their objects, so the UI redraws only what did. */
function take(a: core.CorePlayer): void {
	caughtUp(a.edits);
	const before = state.current?.qid;
	// A failure the core still remembers from before this window opened is not news: it is said when it changes.
	// A message from before the window opened is not told again, until another comes (the same words count again).
	if (old === undefined) {
		old = a.error;
		oldErrors = a.errors ?? 0;
	}
	if (a.error !== old || (a.errors ?? 0) !== oldErrors) old = null;
	// Tuned in, a pause on the same song that neither the follower nor this window asked for (a media key, the tray, the mini
	// player, the phone) is the listener's own: it holds, as the window's Pause does; their play from there goes back to live.
	// A song that ran out (resting) is not a pause.
	if (listening && heard.track && a.track && heard.track.qid === a.track.qid) {
		if (!listenHeld && followWant === 'play' && heard.status === 'playing' && a.status === 'paused' && !a.resting) listenHeld = true;
		else if (listenHeld && heard.status === 'paused' && a.status === 'playing') listenHeld = false;
	}
	heard = a;
	heardAt = performance.now();
	const index = a.track && a.index !== null ? a.index : -1;
	let current: QueueItem | null = null;
	if (a.track) {
		const qid = qidOf(index, a.track);
		current = state.current?.qid === qid ? state.current : (held.items[index - held.start]?.qid === qid ? held.items[index - held.start] : { ...itemOfQueued(a.track), qid });
	}
	const volume = volumeHeld && performance.now() < volumeHeld.until ? volumeHeld.v : a.volume / 100;
	publish({
		...state,
		current,
		index,
		queueLength: a.queue_len,
		playing: a.status === 'playing',
		buffering: a.status === 'loading',
		positionMs: position(),
		durationMs: a.duration_ms || a.track?.duration_ms || 0,
		volume,
		shuffle: a.shuffle,
		repeat: a.repeat,
		error: old !== null && a.error === old ? null : a.error,
		errorId: a.error_id,
		errors: a.errors ?? 0,
		from: a.from,
		available: a.available,
		reason: a.reason ?? null,
		signal: same(state.signal, a.signal) ? state.signal : a.signal,
		sourceBitDepth: a.track?.id !== null && a.track?.id !== undefined ? (seen.get(a.track.id)?.bitDepth ?? null) : null,
		tier: a.tier,
		servedBy: a.served_by,
		exclusive: a.exclusive,
		replaygain: a.replaygain ?? 'off',
		speed: a.speed ?? 1,
		tuning: a.tuning ?? 440,
		tuningAvailable: a.tuning_available ?? false,
		eq: same(state.eq, a.eq) ? state.eq : a.eq,
		station: same(state.station, a.station ?? null) ? state.station : (a.station ?? null),
		listenHeld: !!listening && listenHeld,
		listeningKey: listeningKeyOf(current)
	});
	readQueue(a);
	// A stream from an add-on the window has not heard of (added from somewhere else): the list is read again.
	if (a.served_by && a.served_by !== unknownAddon && !get(addonStore).some((x) => x.id === a.served_by)) {
		unknownAddon = a.served_by;
		void loadAddons();
	}
	// The core writes a play down when it counts: History follows a little after the song changed.
	if (current?.qid !== before) historySoon();
}
let unknownAddon: string | null = null;
/** The failure the core already had when the window first heard from it (undefined: not heard yet; null: none, or it has changed since). */
let old: string | null | undefined;
let oldErrors = 0;

/** Reads the queue from the song playing on, when it changed or the part the window holds is running out. */
function readQueue(a: core.CorePlayer): void {
	const index = a.index ?? 0;
	const end = held.start + held.items.length;
	const changed = a.queue_version !== held.version || a.queue_len !== held.len;
	const outside = index < held.start || index >= end;
	const low = end < a.queue_len && end - index <= QUEUE_LOW;
	if (!changed && !(a.queue_len > 0 && (outside || low))) return;
	const mine = ++queueAsk;
	// Marked as read for now, so the answers that arrive meanwhile do not ask again.
	held = { ...held, version: a.queue_version, len: a.queue_len };
	if (a.queue_len === 0) {
		held = { version: a.queue_version, len: 0, start: 0, items: [] };
		publish({ ...state, queue: held.items, queueStart: 0 });
		return;
	}
	core
		.queueAt(index, QUEUE_AHEAD + 1)
		.then((rows) => {
			if (mine !== queueAsk) return;
			held = { version: a.queue_version, len: a.queue_len, start: index, items: rows.map((r) => ({ ...itemOfQueued(r), qid: qidOf(r.place, r) })) };
			publish({ ...state, queue: held.items, queueStart: held.start });
		})
		.catch(() => {
			if (mine === queueAsk) held = { ...held, version: -1 }; // asked again with the next answer
		});
}

let sent = 0;
let applied = 0;
/** Answers to requests sent before the listener's last command are not shown: they describe the player as it was. */
let barrier = 0;
async function hear(call: () => Promise<core.CorePlayer>): Promise<void> {
	const mine = ++sent;
	const a = await call();
	if (mine <= barrier || mine < applied) return;
	applied = mine;
	take(a);
}

let pollTimer: ReturnType<typeof setTimeout> | undefined;
let polling = false;
async function poll(): Promise<void> {
	clearTimeout(pollTimer);
	await hear(() => core.player()).catch(() => {});
	if (!polling) return;
	// Often while a stream is being asked for, twice a second while something plays or waits, now and then otherwise. Hidden in the
	// tray with no session on, every few seconds: the timers run at full pace there (for a session), and nothing is on screen.
	const away = document.hidden && !listening && !sessionActive.hosting;
	const pause = away ? 5000 : heard.status === 'loading' ? 250 : heard.status !== 'idle' ? 500 : 1500;
	clearTimeout(pollTimer);
	pollTimer = setTimeout(() => void poll(), pause);
}
function pollSoon(): void {
	if (!polling) return;
	clearTimeout(pollTimer);
	pollTimer = setTimeout(() => void poll(), 150);
}

/** Commands reach the core in the order the listener gave them ("shuffle, then play"). A refusal is said here, unless `own`:
 * then the caller says it, and the promise rejects with it. */
let chain: Promise<void> = Promise.resolve();
function command(call: () => Promise<core.CorePlayer>, own = false): Promise<void> {
	barrier = sent;
	const run = chain.then(() => {
		barrier = sent;
		return hear(call);
	});
	chain = run.then(pollSoon, (e) => {
		if (!own && e instanceof Refused) report(e);
	});
	return own ? run : chain;
}

/** The equalizer change waiting for the one on its way (joined, `mergePatch`), and whether one is on its way. */
let eqNext: core.EqPatch | null = null;
let eqSending = false;

/** The most songs one call to the core takes (`MAX_SONGS`). */
const PLAY_CHUNK = 100;

const entriesOf = (items: LibraryItem[]) => items.map(entryOf).filter((e): e is core.PlayEntry => e !== null);
/** A place in a list of `n`, picked at random (0 for an empty list). */
const anyPlace = (n: number) => (n > 0 ? Math.floor(Math.random() * n) : 0);

const player: PlayerAPI = {
	state: ro(playerState),
	now: position,
	position,
	playItems(items, startIndex = 0, opts) {
		if (refusedWhileListening('pick')) return Promise.resolve();
		// A song that is neither a row of the library nor an add-on's track cannot be played: the start moves with what is left out.
		const start = items.slice(0, startIndex).filter((i) => entryOf(i) !== null).length;
		const entries = entriesOf(items);
		if (!entries.length) return Promise.resolve();
		return command(() => core.playEntries(entries, Math.min(start, entries.length - 1), opts?.from));
	},
	async playDescribed(items, start, opts) {
		if (refusedWhileListening('pick') || !items.length) return [];
		// Past the first 100 the list is played from its start place (the songs before it follow at the end): one call plays at most 100.
		const from = Math.max(0, Math.min(start, items.length - 1));
		const songs = (from >= PLAY_CHUNK ? [...items.slice(from), ...items.slice(0, from)] : items).map(describedOf);
		const at = from >= PLAY_CHUNK ? 0 : from;
		const qids: string[] = [];
		// In the commands' order, as followLoad: what was asked before goes first, and a later command is not answered by this one's state.
		barrier = sent;
		const run = chain.then(async () => {
			barrier = sent;
			const a = await core.playSongs(songs.slice(0, PLAY_CHUNK), { at, play: true, autoplay: true, from: opts?.from });
			qids.push(...(a.qids ?? []).map((q) => `q${q}`));
			for (let i = PLAY_CHUNK; i < songs.length; i += PLAY_CHUNK) {
				await hear(async () => {
					const a = await core.enqueueSongs(songs.slice(i, i + PLAY_CHUNK), false);
					qids.push(...a.qids.map((q) => `q${q}`));
					return a;
				});
			}
		});
		chain = run.then(pollSoon, () => {});
		try {
			await run;
		} catch (e) {
			if (e instanceof Refused) report(e);
		}
		return qids;
	},
	playAll(items, opts) {
		return player.playItems(items, state.shuffle ? anyPlace(items.length) : 0, opts);
	},
	shuffleAll(items, opts) {
		if (refusedWhileListening('queue')) return Promise.resolve();
		// Asked in the commands' order: shuffle is on in the core before the queue is put in place.
		void command(() => core.setShuffle(true));
		return player.playItems(items, anyPlace(items.length), opts);
	},
	playLibrary: (offset, opts) => (refusedWhileListening('pick') ? Promise.resolve() : command(() => core.playLibrary(offset, opts?.from, opts?.here, opts?.id))),
	playRows(ids, startIndex = 0, opts) {
		if (!ids.length || refusedWhileListening('pick')) return Promise.resolve();
		return command(() => core.playEntries(ids.map((id) => ({ id })), Math.max(0, Math.min(startIndex, ids.length - 1)), opts?.from));
	},
	play: playNow,
	pause: pauseNow,
	toggle: () => {
		if (!state.current) return;
		if (heard.status === 'playing') pauseNow();
		else playNow();
	},
	next: () => void (refusedWhileListening('skip') || command(() => core.nextTrack())),
	prev: () => void (refusedWhileListening('skip') || command(() => core.previousTrack())),
	seek(ms) {
		if (!refusedWhileListening('skip')) seekNow(ms);
	},
	jumpTo: (i) => void (refusedWhileListening('pick') || command(() => core.jumpTo(i))),
	enqueue(items, opts) {
		if (refusedWhileListening('queue')) return;
		const next = opts?.next === true;
		// The core takes entries or described songs in one call, not both: each run of one kind is a call of its own.
		const runs: ({ entries: core.PlayEntry[] } | { songs: core.DescribedSong[] })[] = [];
		for (const item of items) {
			const entry = entryOf(item);
			const last = runs[runs.length - 1];
			if (entry) {
				if (last && 'entries' in last) last.entries.push(entry);
				else runs.push({ entries: [entry] });
			} else if (last && 'songs' in last && last.songs.length < 100) last.songs.push(describedOf(item));
			else runs.push({ songs: [describedOf(item)] });
		}
		// Added after the playing song, each run goes before the ones added before it: the last is added first.
		for (const run of next ? runs.reverse() : runs)
			void command(() => ('entries' in run ? core.enqueue(run.entries, next) : core.enqueueSongs(run.songs, next)));
	},
	removeAt: (i) => void (refusedWhileListening('queue') || command(() => core.removeFromQueue(i))),
	move: (from, to) => (refusedWhileListening('queue') ? Promise.resolve() : command(() => core.moveInQueue(from, to))),
	setShuffle: (on) => void (refusedWhileListening('queue') || command(() => core.setShuffle(on))),
	setRepeat: (m) => void (refusedWhileListening('queue') || command(() => core.setRepeat(m))),
	setVolume(v) {
		const to = Math.max(0, Math.min(1, v));
		volumeHeld = { v: to, until: performance.now() + 800 };
		publish({ ...state, volume: to });
		void command(() => core.setVolume(Math.round(to * 100)));
	},
	setExclusive: (on) => void command(() => core.setExclusive(on)),
	setReplaygain: (mode) => void command(() => core.setReplaygain(mode)),
	setSpeed: (speed) => void ((speed !== 1 && refusedWhileListening('speed')) || command(() => core.setSpeed(speed))),
	setTuning: (hz) => void command(() => core.setTuning(hz)),
	refresh: () => void poll(),
	setEq(patch) {
		eqNext = mergePatch(eqNext, patch);
		if (eqSending) return;
		eqSending = true;
		void (async () => {
			while (eqNext) {
				const next = eqNext;
				eqNext = null;
				await command(() => core.setEq(next));
			}
			eqSending = false;
		})();
	},
	compareEq: (held) => void command(() => core.compareEq(held)),
	saveEqLook: (name) => command(() => core.saveEqLook(name), true),
	renameEqLook: (id, name) => command(() => core.renameEqLook(id, name), true),
	deleteEqLook: (id) => void command(() => core.deleteEqLook(id)),
	setOutputEq: (name, on) => void command(() => core.setOutputEq(name, on)),
	async exportEq() {
		// The dialog is asked for outside the commands' order, as a file to read is.
		const { path } = await core.exportEq();
		return path;
	},
	async eqFromFile() {
		// The dialog is asked for outside the commands' order: while it is open, play and pause still go through.
		const { path } = await core.pickEqFile();
		if (!path) return false;
		await command(() => core.eqFromFile(path), true);
		return true;
	},
	wholeQueue: async () => (await allPages((o, l) => core.queueAt(o, l))).map(itemOfQueued),
	canRadio: (item) => entryOf(item) !== null,
	startRadio(from) {
		if (refusedWhileListening('pick')) return Promise.resolve();
		let body: core.RadioStart;
		if ('artist' in from && !('title' in from)) body = { artist: from.artist };
		else {
			const item = from as LibraryItem & { qid?: string };
			// The song playing (its place in the queue, as Up next and Now playing hand it): it plays on.
			if (item.qid !== undefined && item.qid === state.current?.qid) body = { playing: true };
			else {
				const song = entryOf(item);
				if (!song) return Promise.resolve();
				body = { song };
			}
		}
		return command(async () => {
			await core.startRadio(body);
			return core.player();
		});
	},
	stopRadio: () =>
		command(async () => {
			await core.stopRadio();
			return core.player();
		}, true).then(
			() => true,
			(e) => {
				if (e instanceof Refused) report(e);
				return false;
			}
		),
	async openLastfm() {
		try {
			const said = await core.openLastfm();
			// In a browser (no shell to open it): the page opens what the core answered, only a Last.fm page.
			if (said.url?.startsWith('https://www.last.fm/')) window.open(said.url, '_blank', 'noopener');
		} catch (e) {
			report(e);
		}
	},
	setListening(l) {
		const name = (v: unknown, or: string) => (typeof v === 'string' && v.trim() ? v.replace(/\s+/g, ' ').trim().slice(0, 60) : or);
		const next = l && typeof l.station === 'string' && l.station.trim() ? { station: name(l.station, 'the session'), host: name(l.host, 'The DJ') } : null;
		if (!next && !listening) return;
		if (next) {
			listening = next;
			// The session's time is the DJ's: no speed of one's own, and a radio of one's own ends.
			if (state.speed !== 1) void command(() => core.setSpeed(1));
			// Nor a repeat: the room's song ends when the DJ's does (Repeat can't be changed while tuned in).
			if (state.repeat !== 'off') void command(() => core.setRepeat('off'));
			if (state.station) void core.stopRadio().catch(() => {});
			// The core refuses skips and picks from anywhere else too (after the two above, which it would refuse).
			void command(async () => {
				await core.setSessionListening(true).catch(() => {});
				return core.player();
			});
			publish({ ...state, listening: next, listenHeld, listeningKey: listeningKeyOf(state.current) });
			return;
		}
		// Tuned out: what plays stays, paused, as this player's own song. A room song still waiting to load never does.
		listening = null;
		listenHeld = false;
		roomSong = null;
		followWant = null;
		loadSeq++;
		publish({ ...state, listening: null, listenHeld: false, listeningKey: null });
		void command(() => core.setPaused(true));
		void command(async () => {
			await core.setSessionListening(false).catch(() => {});
			return core.player();
		});
	},
	async followLoad(item, positionMs, autoplay) {
		const l = listening;
		if (!l) return;
		const mine = ++loadSeq;
		const song = describedOf(item);
		const current = () => mine === loadSeq && listening === l;
		// In the commands' order (after whatever the window asked before, before the next); a later song, or leaving, drops it.
		barrier = sent;
		const run = chain.then(async () => {
			if (!current()) return;
			barrier = sent;
			const play = autoplay && !listenHeld;
			followWant = play ? 'play' : 'pause';
			const a = await core.playSongs([song], { positionMs, play, from: l.station });
			if (!current()) return;
			// The song it starts on (with shuffle on it need not be the first queued).
			const qid = a.start_qid ?? a.qids?.[0];
			roomSong = { key: item.key, qid: typeof qid === 'number' ? `q${qid}` : null };
		});
		chain = run.then(pollSoon, () => {});
		try {
			await run;
		} catch (e) {
			if (!current()) return;
			// Not found here: what played before must not go on under the room's song (the follower pauses, and tries once more).
			roomSong = null;
			if (e instanceof Refused) report(e);
			throw e;
		}
	},
	followSeek(ms) {
		if (listening) seekNow(ms);
	},
	// Sent whatever the last poll said (it may be half a second old, or a song still being found): the core's pause and play
	// are the same asked twice.
	followPlay() {
		if (!listening || listenHeld) return;
		followWant = 'play';
		void command(() => core.setPaused(false));
	},
	followPause() {
		if (!listening) return;
		followWant = 'pause';
		void command(() => core.setPaused(true));
	}
};

/** Play: tuned in, it is also "back to live" (the follower puts the place right). */
function playNow(): void {
	if (listening) followWant = 'play';
	if (listening && listenHeld) {
		listenHeld = false;
		publish({ ...state, listenHeld });
	}
	void command(() => core.setPaused(false));
}

/** Pause: tuned in, it is this listener's own and holds (songs that start meanwhile wait too). */
function pauseNow(): void {
	if (listening && !listenHeld) {
		listenHeld = true;
		publish({ ...state, listenHeld });
	}
	void command(() => core.setPaused(true));
}

/** A seek: the bar moves at once; the core's answer follows. */
function seekNow(ms: number): void {
	const to = Math.max(0, ms);
	heard = { ...heard, position_ms: to };
	heardAt = performance.now();
	publish({ ...state, positionMs: to });
	void command(() => core.seekTo(to / 1000));
}

// ------------------------------------------------------------------------------------------------ the library

const likes = writable<LibraryItem[]>([]);
const playlists = writable<Playlist[]>([]);
const folders = writable<PlaylistFolder[]>([]);
const history = writable<HistoryEntry[]>([]);
const counts = writable<Counts | null>(null);
const loaded = writable(false);
const changed = writable(0);
/** The artists the listener follows, and their records that came out lately (Home's "New releases"). */
const followed = writable<core.FollowedArtist[]>([]);
const releases = writable<core.NewRelease[]>([]);
/** Every list reads its rows again: their own word on what the listener chose not to play is the newest now. */
function relisted(): void {
	blockedNow.set(new Map());
	changed.update((n) => n + 1);
}

const HISTORY_MAX = 500;

/** A like as the core says it now: where it was made (`null` unknown). */
function withOrigins(item: LibraryItem, on: string[] | null | undefined): LibraryItem {
	const { likedOn: _, ...rest } = item;
	return on ? { ...rest, likedOn: on } : rest;
}

async function loadLikes(): Promise<void> {
	likes.set((await allPages((o, l) => core.likedAt(o, l))).map(itemOfRow));
}
const folderOf = (r: core.FolderRow): PlaylistFolder => ({ id: r.id, name: r.name, collapsed: r.collapsed });
async function loadFolders(): Promise<void> {
	folders.set((await core.folders()).map(folderOf));
}
async function loadHistory(): Promise<void> {
	// The library's songs played, the songs played that it does not have (YouTube Music's, an extension's), and the plays on the
	// listener's other devices (an account's mirror), newest first.
	const [own, heard, mirrored] = await Promise.all([
		core.historyAt(0, HISTORY_MAX),
		core.heardAt(0, HISTORY_MAX).catch(() => [] as core.HeardRow[]),
		core.mirroredAt(0, HISTORY_MAX).catch(() => [] as core.MirroredRow[])
	]);
	const entries: HistoryEntry[] = [
		...own.map((r) => ({ item: itemOfRow(r), playedAt: r.played_at_ms })),
		...heard.map((h) => ({ item: itemOfFound(h.source, { id: h.track, title: h.title, artist: h.artist, album: h.album, duration_ms: h.duration_ms, art: h.art, explicit: false, max_tier: null }), playedAt: h.played_at_ms })),
		...mirrored.map((m) => ({ item: itemOfMirrored(m), playedAt: m.playedAtMs, origin: m.deviceName }))
	];
	entries.sort((a, b) => b.playedAt - a.playedAt);
	history.set(entries.slice(0, HISTORY_MAX));
	// A play may change what a smart playlist holds (most played, played lately).
	if (get(playlists).some((p) => p.rules)) await core.playlists().then((rows) => syncPlaylists(rows));
}
/** Stash's mixes too (Home's first shelf), when the core has them; none is fine. */
const loadMixesQuietly = () => loadMixes().catch(() => {});
async function loadFollowing(): Promise<void> {
	const [artists, records] = await Promise.all([core.followedArtists(), core.releases()]);
	followed.set(artists);
	releases.set(records);
}
/** Takes in the core's answer to following an artist, or stopping: the artists followed as they now are. */
function tookFollowed(c: core.FollowedChanged): void {
	followed.set(c.followed);
	if (c.edits !== undefined && (edits === null || c.edits > edits)) edits = c.edits;
}
let historyTimer: ReturnType<typeof setTimeout> | undefined;
function historySoon(): void {
	if (!polling) return;
	clearTimeout(historyTimer);
	historyTimer = setTimeout(() => void loadHistory().catch(() => {}), 4000);
}

/** The playlists as the core lists them; the songs of one are read again only when it changed (or `force` names it). One at a time. */
let playlistChain: Promise<void> = Promise.resolve();
function syncPlaylists(rows: core.PlaylistRow[], force: number[] = []): Promise<void> {
	playlistChain = playlistChain
		.then(async () => {
			const have = new Map(get(playlists).map((p) => [p.id, p]));
			const next = await Promise.all(
				rows.map(async (r): Promise<Playlist> => {
					const id = String(r.id);
					const old = have.get(id);
					// A smart playlist follows the library: it is read again every time.
					const fresh = !old || !!r.rules || force.includes(r.id) || old.items.length !== r.tracks || old.updatedAt !== r.updated_at_ms;
					const items = fresh ? (await allPages((o, l) => core.playlistTracksAt(r.id, o, l))).map(itemOfRow) : old.items;
					const p: Playlist = { id, name: r.name, items, createdAt: r.created_at_ms, updatedAt: r.updated_at_ms };
					if (r.followed) p.followed = true;
					if (r.follows?.startsWith('youtube:')) {
						p.followsTube = r.follows.slice('youtube:'.length);
						if (r.follows_checked_ms) p.followsCheckedAt = r.follows_checked_ms;
					}
					if (r.rules) p.rules = r.rules;
					else if (fresh && !r.followed) playlistOrder(playlistKey(p), items, true);
					if (r.download) p.download = true;
					if (r.folder) p.folder = r.folder;
					if (r.external_id) p.external = r.external_id;
					if (r.cover) p.cover = core.playlistCoverUrl(r.id, r.cover);
					return p;
				})
			);
			playlists.set(next);
		})
		.catch(() => {});
	return playlistChain;
}

/** Takes in the core's answer to a change: the counts and the playlists as they now are. */
function took(c: core.Changed, force: number[] = []): Promise<void> {
	counts.set(c.counts);
	if (c.folders) folders.set(c.folders.map(folderOf));
	if (c.edits !== undefined && (edits === null || c.edits > edits)) edits = c.edits;
	return syncPlaylists(c.playlists, force);
}

/** The core's count of changes to the likes and the playlists that this window has taken in (null until it is read). */
let edits: number | null = null;
let rereading = false;
/** The player's answers carry the core's count of changes: when it moved past this window's own, another window (the
 * mini player) or a shortcut changed the likes or the playlists, and they are read again. */
function caughtUp(now: number | undefined): void {
	if (now === undefined) return;
	// The first answer, or a core started again: nothing to catch up with.
	if (edits === null || now < edits) {
		edits = now;
		return;
	}
	if (now === edits || rereading) return;
	edits = now;
	rereading = true;
	// (History too: a mirror run brings other devices' plays.)
	void Promise.all([core.counts().then(setCounts), loadLikes(), loadFolders(), core.playlists().then((rows) => syncPlaylists(rows)), loadHistory(), loadFollowing(), loadMixesQuietly()])
		.catch(() => {})
		.finally(() => (rereading = false));
}

async function loadLibrary(): Promise<void> {
	await Promise.all([
		core.counts().then(setCounts),
		loadLikes(),
		loadFolders(),
		core.playlists().then((rows) => syncPlaylists(rows, rows.map((r) => r.id))),
		loadHistory(),
		loadFollowing().catch(() => {}),
		loadMixesQuietly()
	]);
}

/** Brings in a playlist file from another player, asked for with the system's own dialog: a new playlist. Null when
 * none was chosen. */
export async function playlistFromFile(): Promise<core.Brought | null> {
	const { path } = await core.pickPlaylistFile();
	if (!path) return null;
	const c = await core.playlistFromFile(path);
	await took(c, [c.brought.id]);
	return c.brought;
}

/** A song known by what it is alone (a Community post's), or by YouTube's name for it too: the core takes these together. */
function isTold(item: LibraryItem): boolean {
	const a = addonRefOf(item);
	const art = item.artwork?.[0]?.url;
	return !a || (a.addon === core.YOUTUBE && (!art || art.startsWith('https://')));
}

/** The library's rows of songs, in their order. One that isn't in the library yet (an add-on's track, a song of a Community post) is made one first. */
async function rowsOf(items: LibraryItem[]): Promise<number[]> {
	const rows = items.map(libIdOf);
	const told = items.flatMap((it, i) => (rows[i] === null && isTold(it) ? [i] : []));
	for (let at = 0; at < told.length; at += PLAY_CHUNK) {
		const part = told.slice(at, at + PLAY_CHUNK);
		const kept = await core.keepTold(part.map((i) => describedOf(items[i]!)));
		counts.set(kept.counts);
		part.forEach((i, n) => (rows[i] = kept.ids[n] ?? null));
	}
	for (const [i, item] of items.entries()) {
		const a = rows[i] === null && !isTold(item) ? addonRefOf(item) : null;
		if (!a) continue;
		const kept = await core.keepFound(a.addon, a.track);
		counts.set(kept.counts);
		rows[i] = kept.id ?? null;
	}
	return rows.map((id) => {
		if (id === null) throw new Refused('That song was not kept in your library', 500);
		return id;
	});
}
const rowOf = async (item: LibraryItem): Promise<number> => (await rowsOf([item]))[0]!;

// ------------------------------------------------------------------------------------------------ saving songs (desktop)

/** Says how a save went: how many songs were put on the list, or that they are on this computer already. */
function savedWords(queued: number, asked: number): string {
	if (queued === 0) return asked === 1 ? 'Already on this computer' : 'Already on this computer, or on the way';
	return queued === 1 ? 'Saving to this computer' : `Saving ${queued} songs to this computer`;
}
/** Saves songs to this computer (an add-on's track is kept in the library first). Answers the words to say. */
export function saveSongs(items: LibraryItem[]): Promise<string> {
	return change(async () => {
		const ids = await rowsOf(items);
		const queued = (await core.saveSongs({ ids })).queued ?? 0;
		// Put on the list, but none of the listener's sources can save songs (or Stash is offline): said, not promised.
		const savers = get(addonStore).some((a) => a.enabled && !a.problem && a.resources.includes('download'));
		if (queued > 0 && get(offline)) return 'Waiting: Stash is offline';
		if (queued > 0 && !savers) return 'Waiting: none of your sources can save songs';
		return savedWords(queued, ids.length);
	});
}
/** Takes songs off the list; saved ones are deleted from this computer and play through the add-ons again. */
export function unsaveSongs(items: LibraryItem[]): Promise<void> {
	return change(async () => {
		const ids = items.map(libIdOf).filter((id): id is number => id !== null);
		await core.unsaveSongs(ids);
		await loadLibrary().catch(() => {});
		relisted();
	});
}

const pid = (id: string) => Number(id);
/** A change shown ahead of the core's answer was refused: the playlist is read again as the core has it. */
const resync = (id: number): Promise<void> =>
	core
		.playlists()
		.then((rows) => syncPlaylists(rows, [id]))
		.catch(() => {});

/** Runs a change; a refusal is said (and the change's promise still rejects, for a caller that waits on it). */
async function change<T>(run: () => Promise<T>): Promise<T> {
	try {
		return await run();
	} catch (e) {
		report(e);
		throw e;
	}
}
/** A change nothing waits on: a refusal is said and that is all. */
const quiet = (p: Promise<unknown>): Promise<void> => p.then(() => {}, () => {});

const library: LibraryAPI = {
	likes: ro(likes),
	playlists: ro(playlists),
	history: ro(history),
	counts: ro(counts),
	loaded: ro(loaded),
	changed: ro(changed),
	like: (item) =>
		quiet(
			change(async () => {
				const id = await rowOf(item);
				const c = await core.likeTrack(id, true);
				// The heart adds the Stash like; a like already here (made on a service) keeps its place in the list.
				const mine: LibraryItem = withOrigins({ ...item, refs: { ...item.refs, [LIB_REF]: String(id) } }, c.liked_on);
				likes.update((l) => (l.some((x) => libIdOf(x) === id) ? l.map((x) => (libIdOf(x) === id ? withOrigins(x, c.liked_on) : x)) : [mine, ...l]));
				await took(c);
				// The list here and the core's count disagree (liked from somewhere else meanwhile): the list is read again.
				if (get(likes).length !== c.counts.liked) await loadLikes();
			})
		),
	unlike: (item) =>
		quiet(
			change(async () => {
				const l = get(likes);
				const id = libIdOf(item) ?? libIdOf(l.find((x) => hearted(x) && sameSong(x, item)) ?? l.find((x) => sameSong(x, item)) ?? { refs: {} });
				if (id === null) return;
				const c = await core.likeTrack(id, false);
				// The heart takes back the Stash like alone: a song liked on a service too stays in the list, under it.
				likes.update((l) => (c.liked_any ? l.map((x) => (libIdOf(x) === id ? withOrigins(x, c.liked_on) : x)) : l.filter((x) => libIdOf(x) !== id)));
				await took(c);
				if (get(likes).length !== c.counts.liked) await loadLikes();
			})
		),
	createPlaylist: (name) =>
		change(async () => {
			const c = await core.createPlaylist(name.trim());
			await took(c);
			const made = get(playlists).find((p) => p.id === String(c.id));
			if (!made) throw new Refused('The playlist was not made', 500);
			return made;
		}),
	followTube: (id) =>
		change(async () => {
			const c = await core.followTube(id);
			await took(c, c.id !== undefined ? [c.id] : []);
			const made = get(playlists).find((p) => p.id === String(c.id));
			if (!made) throw new Refused('The playlist was not made', 500);
			return made;
		}),
	addLink: (text, download) =>
		change(async () => {
			const c = await core.addLink(text, download);
			await took(c, c.playlist !== null ? [c.playlist] : []);
			return { playlist: c.playlist !== null ? String(c.playlist) : null, name: c.name, songs: c.songs, queued: c.queued };
		}),
	followed: ro(followed),
	releases: ro(releases),
	followArtist: (sourceId, id, name, art) =>
		change(async () => {
			tookFollowed(await core.followArtist(sourceId, id, name, art));
		}),
	unfollowArtist: (sourceId, id) =>
		change(async () => {
			tookFollowed(await core.unfollowArtist(sourceId, id));
			// Their records leave Home with them.
			releases.update((all) => all.filter((r) => !(r.source === sourceId && r.artist_id === id)));
		}),
	createSmartPlaylist: (name, rules) =>
		change(async () => {
			const c = await core.createSmartPlaylist(name.trim(), rules);
			await took(c);
			const made = get(playlists).find((p) => p.id === String(c.id));
			if (!made) throw new Refused('The playlist was not made', 500);
			return made;
		}),
	setPlaylistRules: (id, rules) => change(async () => took(await core.setPlaylistRules(pid(id), rules), [pid(id)])),
	renamePlaylist: (id, name) => quiet(change(async () => took(await core.renamePlaylist(pid(id), name.trim())))),
	setPlaylistCover: (id, jpeg) => change(async () => took(await core.setPlaylistCover(pid(id), jpeg))),
	deletePlaylist: (id) => change(async () => took(await core.deletePlaylist(pid(id)))),
	keepSongs: (items) =>
		change(async () => {
			// Each song the library does not have yet is kept; the last answer carries the library as it now is.
			let last: core.Changed | null = null;
			for (const it of items) {
				if (libIdOf(it) !== null) continue;
				const a = addonRefOf(it);
				if (a) last = await core.keepFound(a.addon, a.track);
			}
			if (last) await took(last);
		}),
	songRows: (items) =>
		change(async () => {
			// The library's rows: a song's own, or (a song shown as a source's) the row that source's name for it has.
			const ids = new Set<number>();
			const bySource = new Map<string, string[]>();
			for (const it of items) {
				const id = libIdOf(it);
				if (id !== null) {
					ids.add(id);
					continue;
				}
				const a = addonRefOf(it);
				if (a) bySource.set(a.addon, [...(bySource.get(a.addon) ?? []), a.track.id]);
			}
			for (const [source, refs] of bySource) {
				const { rows } = await core.knownRows(source, refs);
				for (const r of rows) if (r !== null) ids.add(r);
			}
			return [...ids];
		}),
	fillTags: (ids) =>
		change(async () => {
			const r = await core.fillApply(ids);
			void Promise.all([loadLibrary(), loadLikes(), loadHistory()])
				.catch(() => {})
				.then(relisted);
			return r;
		}),
	editTags: (ids, set) =>
		change(async () => {
			const r = await core.editTags(ids, set);
			void Promise.all([loadLibrary(), loadLikes(), loadHistory()])
				.catch(() => {})
				.then(relisted);
			return r;
		}),
	deleteSongs: (what, opts) =>
		change(async () => {
			const c = await core.removeSongs(what, opts);
			await took(c);
			// The question closes as soon as the songs are gone; the lists are read again behind it.
			void Promise.all([loadLibrary(), loadLikes(), loadHistory()])
				.catch(() => {})
				.then(relisted);
			return c;
		}),
	removeSongs: (items) =>
		change(async () => {
			const ids = await library.songRows(items);
			if (!ids.length) return 'Not in your library';
			const c = await core.removeSongs({ ids });
			await took(c);
			await Promise.all([loadLibrary(), loadLikes(), loadHistory()]).catch(() => {});
			relisted();
			const stayed = [
				c.in_playlists ? `${c.in_playlists === 1 ? 'one is' : `${c.in_playlists} are`} in a playlist` : '',
				c.in_folders ? `${c.in_folders === 1 ? 'one is' : `${c.in_folders} are`} in your music folders` : ''
			].filter(Boolean);
			const gone = c.removed === 0 ? 'Nothing removed' : c.removed === 1 ? 'Removed from your library' : `Removed ${c.removed} songs from your library`;
			return stayed.length ? `${gone} · ${stayed.join(', ')}` : gone;
		}),
	async countKept(sourceId, items) {
		const ids = items.map((i) => i.refs[sourceId]).filter((x): x is string => typeof x === 'string');
		if (!ids.length) return 0;
		const { rows } = await core.knownRows(sourceId, ids);
		return rows.filter((r) => r !== null).length;
	},
	addToPlaylist: (id, items) =>
		change(async () => {
			const ids = await rowsOf(items);
			await took(await core.addToPlaylist(pid(id), ids), [pid(id)]);
		}),
	removeFromPlaylist: (id, index) =>
		quiet(
			change(async () => {
				playlists.update((l) => l.map((p) => (p.id === id ? { ...p, items: p.items.filter((_, i) => i !== index) } : p)));
				try {
					await took(await core.removeFromPlaylist(pid(id), index), [pid(id)]);
				} catch (e) {
					await resync(pid(id));
					throw e;
				}
			})
		),
	removeFromPlaylistAt: (id, picks) =>
		change(async () => {
			const places = picks.map((p) => ({ index: p.index, id: libIdOf(p.item) }));
			if (places.some((p) => p.id === null)) return false;
			const c = await core.removeFromPlaylistAt(pid(id), places as { index: number; id: number }[]);
			await took(c, [pid(id)]);
			return c.done === true;
		}),
	moveInPlaylist: (id, from, to) =>
		quiet(
			change(async () => {
				const p = get(playlists).find((x) => x.id === id);
				if (!p || from === to || from < 0 || to < 0 || from >= p.items.length || to >= p.items.length) return;
				// The row lands at once; the core's order follows.
				const items = p.items.slice();
				items.splice(to, 0, ...items.splice(from, 1));
				playlists.update((l) => l.map((x) => (x.id === id ? { ...x, items } : x)));
				try {
					await took(await core.moveInPlaylist(pid(id), from, to), [pid(id)]);
				} catch (e) {
					await resync(pid(id));
					throw e;
				}
			})
		),
	folders: ro(folders),
	createFolder: (name, playlist) =>
		change(async () => {
			const c = await core.createFolder(name.trim(), playlist === undefined ? undefined : pid(playlist));
			await took(c);
			if (c.id === undefined) throw new Refused('The folder was not made', 500);
			return c.id;
		}),
	renameFolder: (id, name) => quiet(change(async () => took(await core.renameFolder(id, name.trim())))),
	deleteFolder: (id) => change(async () => took(await core.deleteFolder(id))),
	foldFolder: (id, collapsed) =>
		quiet(
			change(async () => {
				// Folds at once; the core keeps it for next time.
				folders.update((l) => l.map((f) => (f.id === id ? { ...f, collapsed } : f)));
				await took(await core.foldFolder(id, collapsed));
			})
		),
	moveToFolder: (playlist, folder) =>
		change(async () => {
			// Moves at once; the core's lists follow.
			playlists.update((l) => l.map((p) => (p.id === playlist ? { ...p, folder: folder ?? undefined } : p)));
			try {
				await took(await core.setPlaylistFolder(pid(playlist), folder));
			} catch (e) {
				await resync(pid(playlist));
				throw e;
			}
		}),
	reload: async () => {
		await loadLibrary().catch(() => {});
		relisted();
	}
};

// ------------------------------------------------------------------------------------------------ add-ons

const addonStore = writable<SourceStatus[]>([]);
async function loadAddons(): Promise<void> {
	addonStore.set(await core.addons());
}

const sources: SourcesAPI = {
	status: ro(addonStore),
	reload: () => loadAddons(),
	add: async (link) => addonStore.set(await core.addAddon(link)),
	addTidal: async () => addonStore.set(await core.addStashTidal()),
	remove: async (id) => addonStore.set(await core.removeAddon(id)),
	setEnabled: async (id, on) => addonStore.set(await core.setAddonEnabled(id, on)),
	order: async (ids) => addonStore.set(await core.orderAddons(ids)),
	check: async (id) => {
		const checked = await core.checkAddon(id);
		addonStore.set(checked.addons);
		return { changes: checked.changes, version: checked.version, token: checked.token };
	},
	update: async (id, token) => addonStore.set(await core.updateAddon(id, token))
};

// ------------------------------------------------------------------------------------------------ search

const LIBRARY_RESULTS = 50;
const ADDON_RESULTS = 25;
/** How long YouTube Music's "Albums" filter is waited for, from when the search starts (it is asked beside the rest). */
const ALBUMS_WAIT_MS = 3_000;
const TIERS: Record<string, string> = { low: 'Low', high: 'High', lossless: 'Lossless', hires: 'Hi-res' };

const search: SearchAPI = {
	async search(q, opts) {
		const query = q.trim();
		if (!query) return emptySearch();
		const here = await core.searchLibrary(query, LIBRARY_RESULTS, opts?.signal);
		const lib: SearchSection = { sourceId: LIB_REF, name: 'Your library', items: here.rows.map(itemOfRow) };
		const mine: RankedArtist[] = here.artists.map((a) => ({ sourceId: LIBRARY_SOURCE, id: String(a.id), name: a.name, ...(artOf(a.art) ? { artwork: artOf(a.art) } : {}), ...(channelArtist(a) ? { channel: true } : {}) }));
		const albums: SearchAlbum[] = here.albums.map((a) => ({ sourceId: LIBRARY_SOURCE, id: String(a.id), title: a.title, artist: a.artist, ...(a.year ? { year: a.year } : {}), ...(artOf(a.art) ? { artwork: artOf(a.art) } : {}) }));
		// What is shown first is worked out in sources/rank.ts: the card at the top, the artists in order (an uploader's
		// channel is not one), and the songs with somebody's upload after the catalogue's own.
		const inLibrary = (a: { sourceId: string }) => a.sourceId === LIBRARY_SOURCE;
		const uploads = new Set(here.rows.filter(uploadRow).map((r) => itemOfRow(r).key));
		// The add-ons a search asks: switched on, usable, and offering search. YouTube Music, when it is one of them, is the
		// catalogue and is asked alone (as on the phone and the web): the other sources are asked for a song only as it
		// plays, in the listener's order. Without it, the others are searched, in that order.
		const searchable = get(offline) ? [] : get(addonStore).filter((a) => a.enabled && !a.problem && a.resources.includes('search'));
		const asked = searchable.some((a) => a.id === core.YOUTUBE) ? searchable.filter((a) => a.id === core.YOUTUBE) : searchable;
		// With YouTube Music as the catalogue, what was found is put in order by how well it answers the words typed, as on the
		// phone (rank.ts, relevance). Without it (other add-ons, offline, local files only) everything is as it was.
		const byTube = asked.some((a) => a.id === core.YOUTUBE);
		// Until a catalogue has answered, only a name typed in full is the card at the top (so the card does not change
		// under the listener a moment later); with none to ask, the library's best-named artist is.
		const answer = (sections: SearchSection[], theirArtists: SearchArtist[], theirAlbums: SearchAlbum[], catalogue: { firstArtist?: SearchArtist | null; firstAlbum?: SearchAlbum | null } | null, waiting = false) => {
			const by = byTube ? byWords : byName;
			const artists = rankArtists(mine, theirArtists, query, catalogue?.firstArtist, by);
			const topPick = pickTop(query, artists, albums, waiting ? {} : catalogue, inLibrary, by);
			// Each source's songs best first before they are merged: the merge still starts with the library's.
			const ranked = byTube ? sections.map((s) => ({ ...s, items: rankSongs(s.items, query) })) : sections;
			const top = mergeSongs(ranked, (it) => uploads.has(it.key), undefined, topPick.kind === 'artist' ? topPick.artist.name : undefined);
			return { top, artists, albums: byTube ? rankAlbums(albums, theirAlbums, query) : mergeAlbums(albums, theirAlbums), catalogueAlbums: theirAlbums, topPick };
		};
		if (!asked.length) return { ...answer([lib], [], [], null), playlists: [], bySource: [lib], failed: [], pending: [] };
		opts?.onLibrary?.({ ...answer([lib], [], [], null, true), playlists: [], bySource: [lib], failed: [], pending: asked.map((a) => a.name) });

		const failed: SearchResult['failed'] = [];
		// YouTube Music, when it is one of them, is also asked for the albums, artists and playlists the text names. Its
		// trouble is told with its songs' (the same line to it), so here it only comes back empty.
		// Without YouTube Music, the first extension that keeps a catalogue is asked for the artists and albums.
		const catSource = asked.some((a) => a.id === core.YOUTUBE) ? null : catalogueSource();
		const theirCat: Promise<core.CatFound | null> = catSource
			? core.catFind(core.mornyeKey(catSource)!, query, opts?.signal).catch((e) => {
					if (opts?.signal?.aborted) throw e;
					return null;
				})
			: Promise.resolve(null);
		const more: Promise<core.TubeFound | null> = asked.some((a) => a.id === core.YOUTUBE)
			? core.tubeSearch(query, opts?.signal).catch((e) => {
					if (opts?.signal?.aborted) throw e;
					return null;
				})
			: Promise.resolve(null);
		// Its "Albums" filter too, beside it: it lists albums the search for everything does not (a compilation it shows only
		// as its card). It is given ALBUMS_WAIT_MS; late or failed, the albums are the ones found without it, and nothing is said.
		let albumsIn = !byTube;
		const filtered: Promise<core.TubeAlbum[]> = byTube ? inTime((signal) => core.tubeAlbums(query, signal), ALBUMS_WAIT_MS, [], opts?.signal).finally(() => (albumsIn = true)) : Promise.resolve([]);
		const sections: (SearchSection | null)[] = await Promise.all(
			asked.map(async (a): Promise<SearchSection | null> => {
				try {
					const g = await core.searchAddon(a.id, query, ADDON_RESULTS, opts?.signal);
					if (!g || g.error) {
						failed.push({ sourceId: a.id, name: a.name, message: g?.error?.message ?? 'no answer' });
						return null;
					}
					const tags: Record<string, string> = {};
					for (const t of g.tracks) if (t.max_tier && TIERS[t.max_tier]) tags[t.id] = TIERS[t.max_tier];
					return { sourceId: a.id, name: a.name, items: g.tracks.map((t) => itemOfFound(a.id, t)), tags };
				} catch (e) {
					if (opts?.signal?.aborted) throw e;
					failed.push({ sourceId: a.id, name: a.name, message: said(e) });
					return null;
				}
			})
		);
		const bySource = [lib, ...sections.filter((s): s is SearchSection => s !== null)];
		// In the add-ons' own order, whichever answered first.
		failed.sort((x, y) => asked.findIndex((a) => a.id === x.sourceId) - asked.findIndex((a) => a.id === y.sourceId));
		const tube = await more;
		const fromCat = await theirCat;
		if (!tube && fromCat && catSource) {
			const theirArtists = fromCat.artists.map((a) => catArtistCard(catSource, a));
			const theirAlbums = fromCat.albums.map((a) => catAlbumCard(catSource, a));
			// An extension's catalogue has no card of its own at the top: its artist whose name was typed in full is taken as one.
			const named = theirArtists.find((a) => nameMatch(a.name, query) === 3);
			return { ...answer(bySource, theirArtists, theirAlbums, { firstArtist: named ?? null }), playlists: [], bySource, failed, pending: [] };
		}
		if (!tube) return { ...answer(bySource, [], mergeTubeAlbums([], (await filtered).map(tubeAlbumCard)), null), playlists: [], bySource, failed, pending: [] };
		// The card at the top: the library's artist or album of that name, else what YouTube Music puts first when the
		// typed words name it.
		const theirArtists = tube.artists.map(tubeArtist);
		const first = { firstArtist: tube.top?.kind === 'artist' ? tubeArtist(tube.top.artist) : null, firstAlbum: tube.top?.kind === 'album' ? tubeAlbumCard(tube.top.album) : null };
		const playlists: SearchPlaylist[] = tube.playlists.map((p) => ({ sourceId: core.YOUTUBE, id: p.id, title: p.title, author: p.author, ...(artOf(p.art) ? { artwork: artOf(p.art) } : {}) }));
		const withAlbums = (filteredAlbums: SearchAlbum[]): SearchResult => ({
			...answer(bySource, theirArtists, mergeTubeAlbums(tube.albums.map(tubeAlbumCard), filteredAlbums), first),
			playlists,
			bySource,
			failed,
			pending: []
		});
		// YouTube Music answered before its "Albums" filter: what it found is shown at once, and the filter's albums join the
		// row when they come (once), or not at all.
		if (!albumsIn) opts?.onLibrary?.(withAlbums([]));
		return withAlbums((await filtered).map(tubeAlbumCard));
	}
};

// ------------------------------------------------------------------------------------------------ album and artist pages

const numbered = (sourceId: string, id: string, what: string): number => {
	if (sourceId !== LIBRARY_SOURCE || !/^\d+$/.test(id)) throw new Refused(`That ${what} is not in your library`, 404);
	return Number(id);
};
const artOf = (art: string | null) => {
	const url = core.artUrl(art);
	return url ? [{ url }] : undefined;
};

// YouTube Music's cards and songs as the UI's.
const tubeArtist = (a: core.TubeArtist): SearchArtist => ({ sourceId: core.YOUTUBE, id: a.id, name: a.name, ...(artOf(a.art) ? { artwork: artOf(a.art) } : {}) });
const tubeAlbumCard = (a: core.TubeAlbum): SearchAlbum => ({ sourceId: core.YOUTUBE, id: a.id, title: a.title, artist: a.artist, ...(a.year ? { year: a.year } : {}), ...(artOf(a.art) ? { artwork: artOf(a.art) } : {}) });
const tubeArtistAlbum = (a: core.TubeAlbum) => ({ id: a.id, title: a.title, ...(a.year ? { year: a.year } : {}), ...(artOf(a.art) ? { artwork: artOf(a.art) } : {}) });
const catAlbumCard = (sourceId: string, a: core.CatAlbum): SearchAlbum => ({ sourceId, id: a.id, title: a.title, artist: a.artist, ...(a.year ? { year: a.year } : {}), ...(artOf(a.art) ? { artwork: artOf(a.art) } : {}) });
const catArtistCard = (sourceId: string, a: core.CatArtist): SearchArtist => ({ sourceId, id: a.id, name: a.name, ...(artOf(a.art) ? { artwork: artOf(a.art) } : {}) });
const catArtistAlbum = (a: core.CatAlbum) => ({ id: a.id, title: a.title, ...(a.year ? { year: a.year } : {}), ...(a.tracks ? { trackCount: a.tracks } : {}), ...(artOf(a.art) ? { artwork: artOf(a.art) } : {}) });
/** A song of an extension's page: its album and artist (when the page names them) link to their pages. */
const catTrack = (s: core.FoundTrack, on?: { albumId?: string; artistId?: string | null }): Track => ({
	id: s.id,
	title: s.title,
	artist: s.artist,
	...(s.album ? { album: s.album } : {}),
	...(on?.albumId ? { albumId: on.albumId } : {}),
	...(on?.artistId ? { artistId: on.artistId } : {}),
	...(s.duration_ms ? { durationMs: s.duration_ms } : {}),
	...(s.explicit ? { explicit: true } : {}),
	...(artOf(s.art) ? { artwork: artOf(s.art) } : {})
});
/** The catalogue a search, an artist's page or an album's page is read from: YouTube Music when it is on, else the first
 *  Mornye extension (in the listener's order) that keeps one. Null offline, or when there is none. */
function catalogueSource(): string | null {
	if (get(offline)) return null;
	const usable = get(addonStore).filter((a) => a.enabled && !a.problem);
	if (usable.some((a) => a.id === core.YOUTUBE)) return core.YOUTUBE;
	return usable.find((a) => a.id.startsWith(core.MORNYE) && a.resources.includes('catalogue'))?.id ?? null;
}

const tubeTrack = (s: core.TubeSong): Track => ({
	id: s.id,
	title: s.title,
	artist: s.artist,
	...(s.album ? { album: s.album } : {}),
	...(s.album_id ? { albumId: s.album_id } : {}),
	...(s.artist_id ? { artistId: s.artist_id } : {}),
	...(s.duration_ms ? { durationMs: s.duration_ms } : {}),
	...(s.explicit ? { explicit: true } : {}),
	...(artOf(s.art) ? { artwork: artOf(s.art) } : {})
});

/** A song of YouTube Music's (a card of its home page, of the library) as a song the queue takes. */
export const tubeItem = (s: core.TubeSong): LibraryItem => ({ ...toLibraryItem(tubeTrack(s), { [core.YOUTUBE]: s.id }, 0, core.YOUTUBE), here: false });
/** A card of YouTube Music's as the UI shows it: its title, the line under it, its picture, and the page it opens. */
export const tubeCard = (c: core.TubeCard): { key: string; title: string; sub: string; artwork?: Artwork[]; href?: string; song?: LibraryItem; round?: boolean } => {
	switch (c.kind) {
		case 'song':
			return { key: `s:${c.song.id}`, title: c.song.title, sub: c.song.artist, artwork: artOf(c.song.art), song: tubeItem(c.song) };
		case 'album':
			return { key: `a:${c.album.id}`, title: c.album.title, sub: [c.album.single ? 'Single' : 'Album', c.album.artist, c.album.year ? String(c.album.year) : ''].filter(Boolean).join(' · '), artwork: artOf(c.album.art), href: albumHref({ sourceId: core.YOUTUBE, id: c.album.id }) };
		case 'artist':
			return { key: `r:${c.artist.id}`, title: c.artist.name, sub: 'Artist', artwork: artOf(c.artist.art), href: artistHref({ sourceId: core.YOUTUBE, id: c.artist.id }), round: true };
		case 'playlist':
			return { key: `p:${c.playlist.id}`, title: c.playlist.title, sub: c.playlist.author, artwork: artOf(c.playlist.art), href: albumHref({ sourceId: core.YOUTUBE, id: c.playlist.id }) };
	}
};

const browse: BrowseAPI = {
	async album(sourceId, id) {
		if (sourceId === core.YOUTUBE) {
			// An album's page, or a playlist's (which opens the same way: its songs under who made it).
			if (id.startsWith('MPREb_')) {
				const a = await core.tubeAlbum(id);
				return { id, title: a.title, artist: a.artist, kind: a.single ? 'single' : 'album', tracks: a.songs.map(tubeTrack), ...(a.year ? { year: a.year } : {}), ...(artOf(a.art) ? { artwork: artOf(a.art) } : {}) };
			}
			const p = await core.tubePlaylist(id);
			return { id, title: p.title, artist: p.author, kind: 'playlist', more: p.more, tracks: p.songs.map(tubeTrack), ...(artOf(p.art) ? { artwork: artOf(p.art) } : {}) };
		}
		if (sourceId === core.STASH_TIDAL) {
			// Stash's Tidal's album page: every song numbered on its disc (a Tidal link opens it).
			const a = await core.addonAlbum(sourceId, id);
			const art = artOf(a.art);
			const tracks: Track[] = a.tracks.map((t) => ({
				id: t.id,
				title: t.title,
				artist: t.artist,
				...(t.album ? { album: t.album } : {}),
				...(t.album_id ? { albumId: t.album_id } : {}),
				...(t.duration_ms ? { durationMs: t.duration_ms } : {}),
				...(t.isrc ? { isrc: t.isrc } : {}),
				...(t.explicit ? { explicit: true } : {}),
				...(artOf(t.art) ? { artwork: artOf(t.art) } : {}),
				...(t.number ? { trackNumber: t.number } : {}),
				...(t.volume ? { volumeNumber: t.volume } : {})
			}));
			return { id, title: a.title, artist: a.artist, kind: 'album', tracks, volumeCount: a.volume_count, complete: a.complete, ...(a.track_count ? { trackCount: a.track_count } : {}), ...(a.year ? { year: a.year } : {}), ...(art ? { artwork: art } : {}) };
		}
		const key = core.mornyeKey(sourceId);
		if (key !== null) {
			const a = await core.catAlbum(key, id);
			return { id, title: a.title, artist: a.artist, kind: a.single ? 'single' : 'album', tracks: a.songs.map((s) => catTrack(s, { albumId: id, artistId: a.artist_id })), ...(a.year ? { year: a.year } : {}), ...(artOf(a.art) ? { artwork: artOf(a.art) } : {}) };
		}
		const a = await core.album(numbered(sourceId, id, 'album'));
		const out: Album = { id, title: a.album.title, artist: a.album.artist, tracks: a.rows.map(trackOfRow) };
		if (a.album.year) out.year = a.album.year;
		const art = artOf(a.album.art);
		if (art) out.artwork = art;
		return out;
	},
	async artist(sourceId, id) {
		if (sourceId === core.YOUTUBE) {
			const a = await core.tubeArtist(id);
			return {
				id,
				name: a.name,
				topTracks: a.songs.map(tubeTrack),
				albums: a.albums.map(tubeArtistAlbum),
				singles: a.singles.map(tubeArtistAlbum),
				related: a.related.map((r) => ({ id: r.id, name: r.name, ...(artOf(r.art) ? { artwork: artOf(r.art) } : {}), ...(r.audience ? { listenersText: r.audience } : {}) })),
				more: { albums: a.albums_more, singles: a.singles_more, ...(a.songs_all ? { songs: a.songs_all } : {}) },
				...(a.audience ? { listenersText: a.audience } : {}),
				...(artOf(a.banner ?? null) ? { banner: artOf(a.banner ?? null) } : {}),
				...(a.bio?.text ? { bio: { text: a.bio.text, ...(a.bio.credit ? { credit: a.bio.credit } : {}), ...(a.bio.credit_url ? { creditUrl: a.bio.credit_url } : {}) } } : {}),
				...(artOf(a.art) ? { artwork: artOf(a.art) } : {})
			};
		}
		const key = core.mornyeKey(sourceId);
		if (key !== null) {
			const a = await core.catArtist(key, id);
			return {
				id,
				name: a.name,
				topTracks: a.songs.map((s) => catTrack(s, { artistId: id })),
				albums: a.albums.map(catArtistAlbum),
				singles: a.singles.map(catArtistAlbum),
				...(artOf(a.art) ? { artwork: artOf(a.art) } : {})
			};
		}
		const a = await core.artist(numbered(sourceId, id, 'artist'));
		const out: Artist = {
			id,
			name: a.artist.name,
			topTracks: a.rows.map(trackOfRow),
			withOthers: (a.with ?? []).map(trackOfRow),
			albums: a.albums.map((al) => ({ id: String(al.id), title: al.title, ...(al.year ? { year: al.year } : {}), ...(artOf(al.art) ? { artwork: artOf(al.art) } : {}), trackCount: al.tracks }))
		};
		const art = artOf(a.artist.art);
		if (art) out.artwork = art;
		return out;
	},
	async catalogueArtist(name) {
		// YouTube Music when it is on, else an extension that keeps a catalogue; offline, none.
		const source = catalogueSource();
		const bare = (s: string) => fold(s).replace(/^(?:the|a|an)\s+(?=\S)/, '');
		const wanted = bare(name);
		if (!source || !wanted) return null;
		try {
			let id: string | undefined;
			if (source === core.YOUTUBE) {
				const found = await core.tubeSearch(name);
				id = [...(found.top?.kind === 'artist' ? [found.top.artist] : []), ...found.artists].find((a) => bare(a.name) === wanted)?.id;
			} else {
				const found = await core.catFind(core.mornyeKey(source)!, name);
				id = found.artists.find((a) => bare(a.name) === wanted)?.id;
			}
			return id ? { ...(await this.artist(source, id)), sourceId: source } : null;
		} catch {
			return null;
		}
	},
	async discography(sourceId, id, kind) {
		// Only YouTube Music's artists have more than their page shows; a library artist's page, and an extension's,
		// lists all of theirs.
		if (sourceId !== core.YOUTUBE) {
			const a = await this.artist(sourceId, id);
			return { id, name: a.name, kind, albums: kind === 'albums' ? a.albums : (a.singles ?? []), whole: true };
		}
		const d = await core.tubeDiscography(id, kind);
		return { id, name: d.name, kind, albums: d.albums.map(tubeArtistAlbum), whole: d.whole };
	}
};

// ------------------------------------------------------------------------------------------------ lyrics

/**
 * The core finds them: a file's own (.lrc beside it, or its tags), then the add-ons that have lyrics (the one serving the song first),
 * then LRCLIB unless switched off in Settings. What came from the network the core keeps, so a song is asked for once.
 */
const lyrics: LyricsAPI = {
	async forTrack(item) {
		const id = libIdOf(item);
		if (id !== null) return (await core.lyrics({ id })).lyrics;
		const ref = addonRefOf(item);
		const found = await core.lyrics({ title: item.title, artist: item.artist, album: item.album, durationMs: item.durationMs, isrc: item.isrc, addon: ref?.addon, track: ref?.track.id });
		return found.lyrics;
	}
};

// ------------------------------------------------------------------------------------------------ start

export const app: AppAPI = { player, search, browse, library, lyrics, sources };
export { player, browse, library, lyrics, sources };
export const searchApi = search;

/** Starts asking the core: the player (and keeps asking), the library's lists, the add-ons. Not while the window measures itself. */
function start(): void {
	polling = true;
	void poll();
	// Shown again: up to date at once.
	document.addEventListener('visibilitychange', () => {
		if (!document.hidden) pollSoon();
	});
	// While something plays the position runs on between the core's reports, so the clock and the lyrics move smoothly (not
	// while hidden, unless a session watches the player).
	setInterval(() => {
		if (heard.status === 'playing' && (!document.hidden || listening || sessionActive.hosting)) publish({ ...state, positionMs: position() });
	}, 250);
	void loadAddons().catch(() => {});
	void loadLibrary()
		.catch(() => {})
		.then(() => loaded.set(true));
}

if (typeof window !== 'undefined' && !core.measuring) start();
