/**
 * Community's data rules for the window: what the share service's Community says, checked before anything shows it. The core passes
 * the service's answers through as they are (stashd `/api/community/*`), so every one of them is untrusted here: a field of the wrong
 * type is dropped, a text is cut to the service's own length, and a row that is not a post is left out.
 *
 * Ported from the web player's `src/lib/community/rules.ts` and the app's `CommunityPost` (core/model/community/Community.kt); keep
 * them in step. Unlike the web player's proxy, the core sends this computer's key on a read, so `myVote`, `mine` and `heard` are the
 * service's own answers here (and `hidden` and `expiresAt` come with Your posts).
 */
import { cleanCover, cleanWireTrack, cut, isShareId, type WireTrack } from '../share/rules';

export type PostKind = 'playlist' | 'mix' | 'song';
/** A vote as the service takes it: up, down, or 0 to take it back. */
export type Vote = -1 | 0 | 1;

/** One post in a list. */
export type PostSummary = {
	id: string;
	kind: PostKind;
	title: string;
	/** The poster's "Show my name as" (may be empty). */
	name: string;
	/** How many songs (1 for a song post). */
	count: number;
	/** Up to four album covers (a playlist or mix), only from the known cover hosts. */
	covers: string[];
	/** A song post's cover. */
	art?: string;
	/** A song post's artist. */
	artist?: string;
	/** Epoch ms. */
	createdAt: number;
	up: number;
	down: number;
	/** This computer's vote on it. */
	myVote: Vote;
	/** Posted by this computer's key. */
	mine: boolean;
	/** 30 s of it played from the post, by this key: the vote is open. */
	heard: boolean;
	/** Your posts only: a post the votes hid (only its poster sees it). */
	hidden: boolean;
	/** Your posts only: when it leaves (epoch ms). */
	expiresAt?: number;
};

/** An opened post: the summary plus its frozen songs (`tracks` for a playlist or mix, `track` for a song). */
export type Post = PostSummary & { tracks?: WireTrack[]; track?: WireTrack };

/** A vote's answer: the post's new counts and the vote as stored. */
export type VoteResult = { up: number; down: number; myVote: Vote };

/** `GET /me`: what the confirm step shows before posting. */
export type Me = { postsLeftToday: number; spotsFree: number; blocked: boolean };

/** The service's own limits (share Worker `community-post.js`). */
export const MAX_TITLE = 100;
export const MAX_NAME = 40;
export const MAX_ARTIST = 500;
export const MAX_POST_TRACKS = 500;
export const MAX_COVERS = 4;
/** A sanity bound on a post's up or down count. */
const MAX_VOTES = 1_000_000_000;

const KINDS: readonly PostKind[] = ['playlist', 'mix', 'song'];
// Control characters and bidi overrides never reach the page (the same rule as share/rules.ts).
const BAD = /[\p{Cc}‪-‮⁦-⁩]/gu;

/** Post ids are the service's 8 letters or digits (the same alphabet as share ids). */
export const isPostId = (v: unknown): v is string => isShareId(v);
export const isVote = (v: unknown): v is Vote => v === -1 || v === 0 || v === 1;

/** A text cleaned and cut to `max`; null when it is not text or nothing is left. */
function text(v: unknown, max: number): string | null {
	if (typeof v !== 'string') return null;
	const s = cut(v.replace(BAD, '').trim(), max).trim();
	return s || null;
}
const count = (v: unknown, max = Number.MAX_SAFE_INTEGER): v is number => typeof v === 'number' && Number.isSafeInteger(v) && v >= 0 && v <= max;
const obj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v);

/** A post summary as the service sends it, reduced to known fields; null when it is not one (the row is left out). */
export function cleanSummary(v: unknown): PostSummary | null {
	if (!obj(v)) return null;
	if (!isPostId(v.id) || !KINDS.includes(v.kind as PostKind)) return null;
	const title = text(v.title, MAX_TITLE);
	if (!title) return null;
	if (!count(v.count, MAX_POST_TRACKS) || v.count < 1) return null;
	if (!count(v.createdAt) || v.createdAt < 1 || !count(v.up, MAX_VOTES) || !count(v.down, MAX_VOTES)) return null;
	const out: PostSummary = {
		id: v.id,
		kind: v.kind as PostKind,
		title,
		name: text(v.name, MAX_NAME) ?? '',
		count: v.count,
		covers: [],
		createdAt: v.createdAt,
		up: v.up,
		down: v.down,
		myVote: isVote(v.myVote) ? v.myVote : 0,
		mine: v.mine === true,
		heard: v.heard === true,
		hidden: v.hidden === true
	};
	if (Array.isArray(v.covers)) out.covers = v.covers.slice(0, MAX_COVERS).map(cleanCover).filter((c): c is string => !!c);
	const art = cleanCover(v.art);
	if (art) out.art = art;
	const artist = text(v.artist, MAX_ARTIST);
	if (artist) out.artist = artist;
	if (count(v.expiresAt) && v.expiresAt > 0) out.expiresAt = v.expiresAt;
	return out;
}

/**
 * An opened post: the summary and its songs, each cleaned as a shared song (art only from a cover host). A song that isn't one is
 * left out rather than failing the post; a post with no playable song left is null.
 */
export function cleanPost(v: unknown): Post | null {
	const s = cleanSummary(v);
	if (!s || !obj(v)) return null;
	if (s.kind === 'song') {
		const track = cleanWireTrack(v.track, true);
		return track ? { ...s, track } : null;
	}
	if (!Array.isArray(v.tracks)) return null;
	const tracks = v.tracks
		.slice(0, MAX_POST_TRACKS)
		.map((t) => cleanWireTrack(t, true))
		.filter((t): t is WireTrack => !!t);
	return tracks.length ? { ...s, tracks } : null;
}

/** A vote's answer, checked. */
export function cleanVoteResult(v: unknown): VoteResult | null {
	return obj(v) && count(v.up, MAX_VOTES) && count(v.down, MAX_VOTES) && isVote(v.myVote) ? { up: v.up, down: v.down, myVote: v.myVote } : null;
}

/** `/me`'s answer, checked. */
export function cleanMe(v: unknown): Me | null {
	return obj(v) && count(v.postsLeftToday, 1000) && count(v.spotsFree, 1000) && typeof v.blocked === 'boolean'
		? { postsLeftToday: v.postsLeftToday, spotsFree: v.spotsFree, blocked: v.blocked }
		: null;
}
