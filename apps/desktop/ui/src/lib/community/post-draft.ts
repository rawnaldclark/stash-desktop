/**
 * What "Post to Community" would send, or why it can't be posted, worked out with nothing else in it (post-draft.test.ts).
 * Ported from the app: `CommunityRepository.draft` / `playlistDraft`, `SharedMixRepository.buildDocument` and `withinLimits` (what a
 * post holds), `CommunityPickerViewModel` (what the picker lists) and `PostConfirm.kt` (what the confirm step says). Keep the words in step.
 */
import type { LibraryItem } from '../identity';
import { sameSong } from '../identity';
import { cleanText, wireTrackOf } from '../share/links';
import { cleanWireTrack, cut, type WireTrack } from '../share/rules';
import type { NewPost } from './client';
import { kindLabel } from './chart';
import { MAX_COVERS, MAX_POST_TRACKS, MAX_TITLE, type Me, type PostKind, type PostSummary } from './rules';

/** The service's limits per Community key (DAILY_POSTS, LIVE_POSTS in the share Worker). */
export const DAILY_POSTS = 3;
export const LIVE_POSTS = 20;
/** The picker's recent songs, before anything is typed. */
export const RECENT_SONGS = 20;

/** A post ready to send: a song has one track; `covers` are the playlist's, or the song's own. */
export type Draft = { kind: PostKind; title: string; covers: string[]; tracks: WireTrack[] };
export type Drafted = { draft: Draft } | { problem: string };

/**
 * One song as a post carries it. `row` is what the library says of it (with its cover on the web, its ISRC and its ids, which a song
 * of the queue or of a file with its own picture lacks here); a song that isn't in the library goes as the window knows it.
 */
export const postTrack = (item: LibraryItem, row?: unknown): WireTrack => cleanWireTrack(row, true) ?? wireTrackOf(item, true);

export function songDraft(track: WireTrack): Drafted {
	return { draft: { kind: 'song', title: cut(track.t.trim(), MAX_TITLE), covers: track.art ? [track.art] : [], tracks: [track] } };
}

export function listDraft(kind: 'playlist' | 'mix', name: string, tracks: WireTrack[]): Drafted {
	const held = listProblem(tracks.length);
	if (held) return { problem: held };
	const covers = [...new Set(tracks.map((t) => t.art).filter((a): a is string => !!a))].slice(0, MAX_COVERS);
	return { draft: { kind, title: cut(name.trim(), MAX_TITLE).trim() || 'Playlist', covers, tracks } };
}

/** Why a list of `count` songs can't be posted, or null. */
export function listProblem(count: number): string | null {
	if (count === 0) return 'This playlist is empty.';
	return count > MAX_POST_TRACKS ? `Too many songs to post (${MAX_POST_TRACKS} at most).` : null;
}

/** The draft as `POST /posts` takes it, under `name`. */
export const newPost = (d: Draft, name: string): NewPost => ({
	kind: d.kind,
	name,
	title: d.title,
	body: d.kind === 'song' ? { track: d.tracks[0]! } : { covers: d.covers, tracks: d.tracks }
});

/** "Mix · 34 songs · posting as Maya", "Song · Death Plus · posting as Maya"; without a name yet, the name is left out. */
export function draftLine(d: Draft, name: string): string {
	const what = d.kind === 'song' ? d.tracks[0]!.a : `${d.tracks.length} ${d.tracks.length === 1 ? 'song' : 'songs'}`;
	return [kindLabel(d.kind), what, name ? `posting as ${name}` : ''].filter((s) => s.trim()).join(' · ');
}

/** The frozen-copy note. */
export function frozenNote(d: Draft): string {
	const stays = 'It stays up for 90 days, and you can take it down any time.';
	if (d.kind === 'song') return `Everyone with Community turned on will see this song. ${stays}`;
	const these = d.tracks.length === 1 ? 'this song exactly as it is' : `these ${d.tracks.length} songs exactly as they are`;
	return `Everyone with Community turned on will see ${these} now. Later changes to your ${d.kind} won’t show. ${stays}`;
}

export const limitsLine = (me: Me): string => `${me.postsLeftToday} of ${DAILY_POSTS} posts left today · ${me.spotsFree} of ${LIVE_POSTS} spots free`;

/**
 * Your own post in `mine` that `d` made, if a post whose answer never came did go up: the same kind, title, count and (a song's)
 * artist, made since shortly before `sentAt` (the two clocks may differ by some minutes).
 */
export function postedAlready(d: Draft, mine: readonly PostSummary[], sentAt: number): PostSummary | undefined {
	const same = (a: string | undefined, b: string) => cleanText(a ?? '', 500) === cleanText(b, 500);
	return mine.find(
		(p) => p.kind === d.kind && same(p.title, d.title) && p.count === d.tracks.length && (d.kind !== 'song' || same(p.artist, d.tracks[0]!.a)) && p.createdAt > sentAt - 15 * 60_000
	);
}

// ---- The picker

/** Something the picker lists: a playlist or a mix with its songs, or a song. */
export type PickList = { kind: 'playlist' | 'mix'; id: string; name: string; items: LibraryItem[]; cover?: string };

const folded = (s: string) => s.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase();

/** Your playlists and mixes by name, not the empty ones; with words typed, those whose name has every word. */
export function pickLists(lists: readonly PickList[], typed: string): PickList[] {
	const words = folded(typed).split(/\s+/).filter(Boolean);
	return lists
		.filter((l) => l.items.length > 0 && words.every((w) => folded(l.name).includes(w)))
		.sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
}

/** What was played on this computer lately, each song once, newest first. */
export function recentSongs(history: readonly { item: LibraryItem; origin?: string }[], max = RECENT_SONGS): LibraryItem[] {
	const out: LibraryItem[] = [];
	for (const h of history) {
		if (out.length >= max) break;
		if (!h.origin && !out.some((i) => sameSong(i, h.item))) out.push(h.item);
	}
	return out;
}
