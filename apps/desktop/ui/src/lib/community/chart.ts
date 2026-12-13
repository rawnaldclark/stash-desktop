/**
 * What the Community screens show, worked out from the posts with nothing else in it, so the rules are unit-tested (chart.test.ts).
 * Ported from the app's `CommunityUi.kt` (topChart, listUi, votePill, needsListen, ageOf, daysLeft, coverUrls) and `CommunityRows.kt`
 * (postFacts, postLength, postHeadline, posterLine), and the vote helpers of its `CommunityViewModel.kt`. Top follows the app, not the
 * web player's "hot" order: this week's posts by score then newest; with fewer than 5 of them, every post and no "this week".
 */
import { cleanCover } from '../share/rules';
import type { Post, PostSummary, Vote } from './rules';

/** A week: what "this week" counts back from now. */
export const WEEK_MS = 7 * 86_400_000;
/** Fewer posts than this in the last week, and Top shows every live post instead (and stops saying "this week"). */
export const TOP_WEEK_MIN = 5;
/** About how many posts a Home shelf shows. */
export const HOME_SHELF = 12;

/** The chart's order: score (up - down) high to low, the newer first between equals (then the feed's own order, for a stable sort). */
const byScore = (a: PostSummary, b: PostSummary): number => b.up - b.down - (a.up - a.down) || b.createdAt - a.createdAt;
const sorted = (posts: readonly PostSummary[]): PostSummary[] => [...posts].sort(byScore);

/** The chart: `posts` by score; `thisWeek` when it is the last 7 days' only. */
export type Chart = { posts: PostSummary[]; thisWeek: boolean };

/**
 * Top this week: the posts made in the last 7 days by score, then newest. With fewer than TOP_WEEK_MIN of them it is every live post
 * by score (the service keeps a post 90 days) and `thisWeek` is false. A post dated after `now` (this clock behind the service's)
 * counts as this week.
 */
export function topChart(posts: readonly PostSummary[], now: number): Chart {
	const week = posts.filter((p) => now - p.createdAt < WEEK_MS);
	return week.length >= TOP_WEEK_MIN ? { posts: sorted(week), thisWeek: true } : { posts: sorted(posts), thisWeek: false };
}

/** See all's lists. Top and New come from one feed (`/feed`, up to 100 posts), ordered here; Your posts is `/mine`. */
export type Segment = 'top' | 'new' | 'mine';
/** Which load a list holds: the feed (Top, New, Home) or Your posts. */
export type Source = 'feed' | 'mine';

/** One post in a list: its `rank` on the chart, or null where ranks mean nothing (New, Your posts). */
export type RankedPost = { rank: number | null; post: PostSummary };

export type ListUi =
	| { kind: 'loading' }
	| { kind: 'failed' }
	| { kind: 'empty' }
	| {
			kind: 'ready';
			/** The #1 (Top): null on New and Your posts. */
			hero: PostSummary | null;
			rows: RankedPost[];
			/** False when the chart had to reach past the last 7 days: it says "Top", not "this week". */
			thisWeek: boolean;
			/** Top's tail when the chart is this week's: every other live post, unranked, in the chart's order. Empty everywhere else. */
			earlier: PostSummary[];
	  };

/**
 * The list `state` shows on `segment`, with "this week" counted back from `now`. A state still holding another source's list (the
 * frame between a tab and the load it starts) reads as loading, so Your posts never flashes the chart's posts.
 */
export function listUi(state: { source: Source; posts: readonly PostSummary[] | null; failed: boolean }, segment: Segment, now: number): ListUi {
	const want: Source = segment === 'mine' ? 'mine' : 'feed';
	const posts = state.posts;
	if (state.source !== want) return { kind: 'loading' };
	if (posts === null) return state.failed ? { kind: 'failed' } : { kind: 'loading' };
	if (!posts.length) return { kind: 'empty' };
	if (segment === 'new') {
		return { kind: 'ready', hero: null, rows: [...posts].sort((a, b) => b.createdAt - a.createdAt).map((post) => ({ rank: null, post })), thisWeek: true, earlier: [] };
	}
	if (segment === 'mine') return { kind: 'ready', hero: null, rows: posts.map((post) => ({ rank: null, post })), thisWeek: true, earlier: [] };
	const chart = topChart(posts, now);
	const charted = new Set(chart.posts.map((p) => p.id));
	return {
		kind: 'ready',
		hero: chart.posts[0]!,
		rows: chart.posts.slice(1).map((post, i) => ({ rank: i + 2, post })),
		thisWeek: chart.thisWeek,
		earlier: chart.thisWeek ? sorted(posts.filter((p) => !charted.has(p.id))) : []
	};
}

/** The chart in its order, hero first (not the Earlier posts). */
export const chartPosts = (ui: Extract<ListUi, { kind: 'ready' }>): PostSummary[] => [...(ui.hero ? [ui.hero] : []), ...ui.rows.map((r) => r.post)];

/**
 * Home's two shelves, from one feed: the chart's posts first, then Earlier (when the chart is this week's), split into playlists and
 * mixes ("lists") and songs. Each holds at most `per` posts.
 */
export function homeShelves(posts: readonly PostSummary[], now: number, per = HOME_SHELF): { lists: PostSummary[]; songs: PostSummary[] } {
	const chart = topChart(posts, now);
	const charted = new Set(chart.posts.map((p) => p.id));
	const ordered = chart.thisWeek ? [...chart.posts, ...sorted(posts.filter((p) => !charted.has(p.id)))] : chart.posts;
	return {
		lists: ordered.filter((p) => p.kind !== 'song').slice(0, per),
		songs: ordered.filter((p) => p.kind === 'song').slice(0, per)
	};
}

// ---- Votes

/** `post` as if `value` were now this computer's vote: the change a vote shows at once. */
export function withVote<T extends PostSummary>(post: T, value: Vote): T {
	return {
		...post,
		up: post.up - (post.myVote === 1 ? 1 : 0) + (value === 1 ? 1 : 0),
		down: post.down - (post.myVote === -1 ? 1 : 0) + (value === -1 ? 1 : 0),
		myVote: value
	};
}

/** Tapping up (1) or down (-1). Tapping your current vote again takes it back (0). */
export const nextVote = (post: Pick<PostSummary, 'myVote'>, tapped: 1 | -1): Vote => (post.myVote === tapped ? 0 : tapped);

/** A tap waits for a listen when it would cast a vote (not take one back) on a post not heard yet. */
export const needsListen = (post: Pick<PostSummary, 'myVote' | 'heard'>, tapped: 1 | -1): boolean => !post.heard && nextVote(post, tapped) !== 0;

/** What a post's vote control shows: the score, this computer's vote, and (until the post is heard) the arrows that would vote dimmed. */
export function votePill(post: Pick<PostSummary, 'up' | 'down' | 'myVote' | 'mine' | 'heard'>) {
	const listenFirst = !post.mine && !post.heard;
	return {
		score: post.up - post.down,
		upLit: post.myVote === 1,
		downLit: post.myVote === -1,
		enabled: !post.mine,
		listenFirst,
		upDimmed: listenFirst && post.myVote !== 1,
		downDimmed: listenFirst && post.myVote !== -1
	};
}

/**
 * Whether a vote came back stored but not counted: the service counts at most two votes each way per post from one internet
 * connection, so a third from the same home is kept but leaves the total where it was. `before` is what the service last said.
 */
export function notCounted(before: Pick<PostSummary, 'up' | 'down' | 'myVote'>, sent: Vote, after: { up: number; down: number }): boolean {
	if (sent === 1) return before.myVote !== 1 && after.up <= before.up;
	if (sent === -1) return before.myVote !== -1 && after.down <= before.down;
	return false;
}

// ---- Words about a post

/** How long ago a post went up, in the unit a list shows it in. */
export type Age = { unit: 'now' } | { unit: 'minutes' | 'hours' | 'days'; n: number };

/** The age of something made at `then`, counted to `now`. A clock behind `then` reads as just now. */
export function ageOf(then: number, now: number): Age {
	const minutes = Math.floor(Math.max(0, now - then) / 60_000);
	if (minutes < 1) return { unit: 'now' };
	if (minutes < 60) return { unit: 'minutes', n: minutes };
	if (minutes < 24 * 60) return { unit: 'hours', n: Math.floor(minutes / 60) };
	return { unit: 'days', n: Math.floor(minutes / (24 * 60)) };
}

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** `age` as a list shows it ("3d"), or spelled out (`long`: "3 days ago"). */
export function ageText(age: Age, long = false): string {
	if (age.unit === 'now') return 'just now';
	if (long) return `${plural(age.n, age.unit.slice(0, -1), age.unit)} ago`;
	return `${age.n}${age.unit === 'minutes' ? 'm' : age.unit === 'hours' ? 'h' : 'd'}`;
}

/** Whole days until `expiresAt` (Your posts' "Leaves in 26 days"); 0 is today, null when the service didn't say. */
export const daysLeft = (expiresAt: number | undefined | null, now: number): number | null =>
	expiresAt === undefined || expiresAt === null ? null : Math.floor(Math.max(0, expiresAt - now) / 86_400_000);

export const kindLabel = (kind: PostSummary['kind']): string => (kind === 'mix' ? 'Mix' : kind === 'song' ? 'Song' : 'Playlist');

/** What the post is: "Playlist · 42 songs", "Mix · 34 songs", or a song's "Song · Death Plus". */
export function postFacts(post: Pick<PostSummary, 'kind' | 'count' | 'artist'>): string {
	const what = post.kind === 'song' ? (post.artist ?? '') : plural(post.count, 'song', 'songs');
	return [kindLabel(post.kind), what].filter((s) => s.trim()).join(' · ');
}

/** A playlist or mix post's length in whole minutes (0 when no song says how long it is). */
export const lengthMinutes = (post: Pick<Post, 'tracks'>): number => Math.floor((post.tracks ?? []).reduce((n, t) => n + (t.d ?? 0), 0) / 60_000);

/** A playlist's length: "5 min", "1 h", "2 h 11 min"; null when no song says how long it is. */
export function postLength(minutes: number): string | null {
	if (minutes <= 0) return null;
	if (minutes < 60) return `${minutes} min`;
	return minutes % 60 === 0 ? `${minutes / 60} h` : `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

/** A post's page: "Playlist · 42 songs · 2 h 11 min", "Mix · 34 songs", or a song's artist. */
export function postHeadline(post: Post): string {
	if (post.kind === 'song') return post.track?.a ?? post.artist ?? '';
	return [postFacts(post), postLength(lengthMinutes(post))].filter((s): s is string => !!s).join(' · ');
}

/**
 * Who posted it and when: "Maya · 3d". Your own post drops the name, and on Your posts (`ownList`) adds how long it has left:
 * "3d · Leaves in 26 days". `long` spells the age out (a screen reader).
 */
export function posterLine(post: PostSummary, now: number, ownList = false, long = false): string {
	const left = daysLeft(post.expiresAt, now);
	const leaves = !ownList || left === null ? null : left === 0 ? 'Leaves today' : `Leaves in ${plural(left, 'day', 'days')}`;
	return [post.mine || !post.name ? null : post.name, ageText(ageOf(post.createdAt, now), long), leaves].filter((s): s is string => !!s).join(' · ');
}

/** The covers to draw: the song's own cover, or a playlist's up to four. Only cover-host links are ever loaded. */
export const coverUrls = (post: Pick<PostSummary, 'kind' | 'art' | 'covers'>): string[] =>
	(post.kind === 'song' ? (post.art ? [post.art] : []) : post.covers).map(cleanCover).filter((c): c is string => !!c);
