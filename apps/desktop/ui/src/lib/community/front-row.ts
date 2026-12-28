/**
 * Front row's rules (Community redrawn 2026-12-26), ported from the app's `FrontRowUi.kt`: what stands in front and in which order, its
 * sentence as pieces, and how its words light up. Nothing else in it, so all of it is unit-tested (front-row.test.ts); FrontRow.svelte
 * only draws these.
 */
import type { Live, LiveSession, StationSummary } from '../sessions/rules';
import { hereText, type StripCard } from '../sessions/strip';
import { cleanCover } from '../share/rules';
import { ageOf, ageText, coverUrls, postFacts } from './chart';
import type { PostSummary } from './rules';

/** One thing that can stand in Front row: a post, or a station on the air. `id` is unique in the row. */
export type FrontItem = { kind: 'post'; id: string; post: PostSummary } | { kind: 'live'; id: string; station: StationSummary; live: Live };

/** Home's Front row: at most this many posts, and this many stations on the air. */
export const FRONT_POSTS = 5;
export const FRONT_LIVE = 2;
/** How many wait beside the one in front. */
export const FRONT_NEXT = 3;
/** The second station on the air comes after this many posts. */
const POSTS_BETWEEN = 3;

/**
 * Front row from the chart's `posts` (best first) and the stations on the air (`stripCards`: the ones followed first): a station leads,
 * then three posts, the second station, and the rest of the posts. A full session can't be joined and your own is not news to you.
 */
export function frontRow(posts: readonly PostSummary[], live: readonly StripCard[], own: string | null = null, maxPosts = FRONT_POSTS, maxLive = FRONT_LIVE): FrontItem[] {
	const rooms = live
		.filter((c) => !c.live.full && c.station.id !== own)
		.slice(0, maxLive)
		.map((c): FrontItem => ({ kind: 'live', id: `l${c.station.id}`, station: c.station, live: c.live }));
	const top = posts.slice(0, maxPosts).map((post): FrontItem => ({ kind: 'post', id: `p${post.id}`, post }));
	return [...rooms.slice(0, 1), ...top.slice(0, POSTS_BETWEEN), ...rooms.slice(1), ...top.slice(POSTS_BETWEEN)];
}

/** Where the one with `id` is, or the first when it has left the row (taken down, off the air, never picked). */
export const frontIndex = (row: readonly FrontItem[], id: string | null): number => Math.max(0, row.findIndex((f) => f.id === id));

/** The next `count` after `index`, going round; never the one in front, and none twice. */
export const nextAfter = (row: readonly FrontItem[], index: number, count = FRONT_NEXT): FrontItem[] =>
	Array.from({ length: Math.max(0, Math.min(count, row.length - 1)) }, (_, i) => row[(index + 1 + i) % row.length]!);

/** The cover it shows: a post's first, or the song playing on a station. Only cover-host links are ever loaded. */
export const frontCover = (f: FrontItem): string | undefined => (f.kind === 'post' ? coverUrls(f.post)[0] : (cleanCover(f.live.track?.art) ?? undefined));

// ---- What stands at the front

/**
 * One that stands at the front, or stood there last and is still whole under the new one. `n` is its own; `over`: it came up over
 * another, so it dissolves in and its words light up. That is settled when it comes and never changes: one that was simply there (the
 * first, or anything with motion off) must not fade in again later, when the next one moves up over it.
 */
export type FrontLayer = { n: number; item: FrontItem; over: boolean };

/**
 * The layers once `to` is the one in front. The same one again (its votes, the song a station plays) keeps its place; another comes up
 * over the last, whoever put it there: a turn, a click, or a station that answered after the posts were up. `n` is the new one's.
 */
export function frontLayers(layers: readonly FrontLayer[], to: FrontItem | undefined, n: number, still = false): FrontLayer[] {
	if (!to) return [];
	const top = layers.at(-1);
	if (top?.item.id === to.id) return [...layers.slice(0, -1), { ...top, item: to }];
	return [...(still ? [] : layers.slice(-2)), { n, item: to, over: !!top && !still }];
}

// ---- The sentence

/** A run of a sentence: a name or a title (`strong`, bright), or the words between them (a step back). */
export type Piece = { text: string; strong: boolean };

const name = (text: string): Piece => ({ text, strong: true });
const words = (text: string): Piece => ({ text, strong: false });

/** "Maya made Late night drive", "Sam posted Climb"; yours as "You made" and "You posted". */
export function postSentence(post: Pick<PostSummary, 'kind' | 'title' | 'name' | 'mine'>): Piece[] {
	const did = post.kind === 'song' ? 'posted' : 'made';
	return post.mine ? [words(`You ${did} `), name(post.title)] : [name(post.name || 'Someone'), words(` ${did} `), name(post.title)];
}

/** "Jo is live, playing Let It Happen", or "Jo is live" between songs. */
export function liveSentence(station: Pick<StationSummary, 'name' | 'hostName'>, live: Pick<Live, 'track'>): Piece[] {
	const who = name(station.hostName?.trim() || station.name);
	return live.track?.t ? [who, words(' is live, playing '), name(live.track.t)] : [who, words(' is live')];
}

export const sentenceOf = (f: FrontItem): Piece[] => (f.kind === 'post' ? postSentence(f.post) : liveSentence(f.station, f.live));

/** The sentence as plain text, for a screen reader. */
export const plain = (pieces: readonly Piece[]): string => pieces.map((p) => p.text).join('');

/** Under the sentence: "Playlist · 42 songs", a song's artist, or a session's "Tame Impala · 14 here". */
export function factsOf(f: FrontItem): string {
	if (f.kind === 'post') return f.post.kind === 'song' ? (f.post.artist ?? '') : postFacts(f.post);
	return [f.live.track?.a, f.live.listeners > 0 ? hereText(f.live.listeners) : 'Just the host'].filter((s): s is string => !!s?.trim()).join(' · ');
}

/** The small line over the sentence: "3 days ago", or "Live now". */
export const kickerOf = (f: FrontItem, now: number): string => (f.kind === 'post' ? ageText(ageOf(f.post.createdAt, now), true) : 'Live now');

// ---- Words lighting up, like lyrics

/** The first word waits this long (the old sentence is going), then one comes every WORD_EVERY_MS. */
export const WORD_FIRST_MS = 250;
export const WORD_EVERY_MS = 95;

/** One word of a sentence, the space after it included, and when it lights up. */
export type LitWord = Piece & { at: number };

/** The sentence word by word, each with its delay and the space after it. A name of three words lights up as three. */
export function litWords(pieces: readonly Piece[]): LitWord[] {
	const out: LitWord[] = [];
	for (const p of pieces) {
		const last = out.at(-1);
		if (last && /^\s/.test(p.text) && !/\s$/.test(last.text)) last.text += ' ';
		for (const text of p.text.match(/\S+\s*/g) ?? []) out.push({ text, strong: p.strong, at: WORD_FIRST_MS + out.length * WORD_EVERY_MS });
	}
	return out;
}

/** The next one comes to the front by itself after this long, until someone touches the row. */
export const FRONT_EVERY_MS = 7_000;
