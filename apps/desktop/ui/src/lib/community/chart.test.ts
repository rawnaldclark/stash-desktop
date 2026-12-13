import { describe, expect, it } from 'vitest';
import {
	ageOf,
	ageText,
	chartPosts,
	coverUrls,
	daysLeft,
	homeShelves,
	listUi,
	needsListen,
	nextVote,
	notCounted,
	postFacts,
	postHeadline,
	posterLine,
	topChart,
	votePill,
	withVote,
	type ListUi
} from './chart';
import type { Post, PostSummary } from './rules';

const hour = 3_600_000;
const day = 24 * hour;
const now = 40 * day;

/** Heard unless a test says otherwise. */
function post(id: string, o: Partial<PostSummary> & { age?: number } = {}): PostSummary {
	const { age = day, ...rest } = o;
	return { id, kind: 'playlist', title: `t${id}`, name: 'Maya', count: 4, covers: [], createdAt: now - age, up: 3, down: 1, myVote: 0, mine: false, heard: true, hidden: false, ...rest };
}

// The list in the service's "hot" order, which is neither a top nor a newest. Scores: a 2, b 2 (newer than a), c 5 but 10 days old,
// d -1, e 0, f 0 (newer than e).
const a = post('AAAAAAAA', { age: 2 * day });
const b = post('BBBBBBBB', { age: day });
const c = post('CCCCCCCC', { age: 10 * day, up: 6 });
const d = post('DDDDDDDD', { age: hour, up: 0 });
const e = post('EEEEEEEE', { age: 3 * day, up: 1 });
const f = post('FFFFFFFF', { age: 2 * hour, up: 1 });
const hot = [d, f, b, a, e, c];
const ids = (ps: PostSummary[]) => ps.map((p) => p.id[0]).join('');
const feed = (posts: PostSummary[]) => ({ source: 'feed' as const, posts, failed: false });
const ready = (ui: ListUi) => {
	if (ui.kind !== 'ready') throw new Error(`not ready: ${ui.kind}`);
	return ui;
};
/** Five posts this week, so the chart is this week's, plus older ones. */
const week = [a, b, d, e, f];

describe('Top this week', () => {
	it('is the week’s posts by votes, the newer first between equals', () => {
		const chart = topChart([...week, c], now);
		expect(chart.thisWeek).toBe(true);
		expect(ids(chart.posts)).toBe('BAFED'); // b then a (2 each, b newer), f then e (0 each, f newer), d (-1)
		expect(chart.posts.map((p) => p.id)).not.toContain(c.id);
	});

	it('with fewer than five posts this week is every live post by votes, and isn’t this week’s', () => {
		const four = topChart([a, b, c, d, e], now); // c is 10 days old: only 4 this week
		expect(four.thisWeek).toBe(false);
		expect(ids(four.posts)).toBe('CBAED');
	});

	it('the threshold is exactly five', () => {
		expect(topChart([a, b, d, e], now).thisWeek).toBe(false);
		expect(topChart([a, b, d, e, f], now).thisWeek).toBe(true);
	});

	it('a post dated ahead of this clock counts as this week', () => {
		const ahead = post('GGGGGGGG', { age: -2 * hour });
		const chart = topChart([ahead, a, b, d, e], now);
		expect(chart.thisWeek).toBe(true);
		expect(chart.posts.map((p) => p.id)).toContain(ahead.id);
	});

	it('a post of exactly seven days is no longer this week', () => {
		expect(topChart([post('HHHHHHHH', { age: 7 * day }), a, b, d, e], now).thisWeek).toBe(false);
	});

	it('equal score and equal time keep the feed’s own order', () => {
		const x = post('XXXXXXXX', { age: day });
		const y = post('YYYYYYYY', { age: day });
		expect(ids(topChart([x, y, a, b, d], now).posts.filter((p) => p.id === x.id || p.id === y.id))).toBe('XY');
	});
});

describe('the lists', () => {
	it('Top makes the chart’s number one the hero, ranks the rest from 2, and ends with the older post', () => {
		const ui = ready(listUi(feed([...hot]), 'top', now));
		expect(ui.hero?.id).toBe(b.id);
		expect(ui.rows.map((r) => r.rank)).toEqual([2, 3, 4, 5]);
		expect(ids(ui.rows.map((r) => r.post))).toBe('AFED');
		expect(ui.thisWeek).toBe(true);
		expect(ids(ui.earlier)).toBe('C');
	});

	it('Top continues with the older posts under Earlier, in the chart’s order, none twice', () => {
		const old1 = post('OOOOOOO1', { age: 20 * day, up: 1 });
		const old2 = post('OOOOOOO2', { age: 12 * day, up: 4 });
		const old3 = post('OOOOOOO3', { age: 30 * day, up: 4 });
		const ui = ready(listUi(feed([old1, ...week, old2, old3]), 'top', now));
		expect(ui.earlier.map((p) => p.id)).toEqual([old2.id, old3.id, old1.id]); // 3 each (newer first), then 0
		const shown = [ui.hero!, ...ui.rows.map((r) => r.post), ...ui.earlier].map((p) => p.id);
		expect(new Set(shown).size).toBe(shown.length);
		expect(shown.length).toBe(8);
		expect(chartPosts(ui).length).toBe(5);
	});

	it('with fewer than five posts this week Top shows every post and has no Earlier part', () => {
		const ui = ready(listUi(feed([a, b, c, d]), 'top', now));
		expect(ui.thisWeek).toBe(false);
		expect(ui.earlier).toEqual([]);
		expect(ids([ui.hero!, ...ui.rows.map((r) => r.post)])).toBe('CBAD');
	});

	it('a post dated ahead of the clock is this week’s, not Earlier', () => {
		const ahead = post('GGGGGGGG', { age: -5 * day });
		const ui = ready(listUi(feed([ahead, ...week]), 'top', now));
		expect(ui.earlier).toEqual([]);
		expect(chartPosts(ui).map((p) => p.id)).toContain(ahead.id);
	});

	it('New is every post newest first, with no hero, no ranks and no Earlier', () => {
		const ui = ready(listUi(feed(hot), 'new', now));
		expect(ui.hero).toBeNull();
		expect(ui.rows.map((r) => r.rank)).toEqual([null, null, null, null, null, null]);
		expect(ids(ui.rows.map((r) => r.post))).toBe('DFBAEC');
		expect(ui.earlier).toEqual([]);
	});

	it('Your posts keep the order they came in, with no hero and no ranks', () => {
		const ui = ready(listUi({ source: 'mine', posts: [e, c, a], failed: false }, 'mine', now));
		expect(ui.hero).toBeNull();
		expect(ids(ui.rows.map((r) => r.post))).toBe('ECA');
		expect(ui.rows.every((r) => r.rank === null)).toBe(true);
	});

	it('nothing yet is loading, a failed first load is an error, and an empty list is empty', () => {
		expect(listUi({ source: 'feed', posts: null, failed: false }, 'top', now)).toEqual({ kind: 'loading' });
		expect(listUi({ source: 'feed', posts: null, failed: true }, 'top', now)).toEqual({ kind: 'failed' });
		expect(listUi({ source: 'feed', posts: [], failed: false }, 'top', now)).toEqual({ kind: 'empty' });
	});

	it('a list still from another source reads as loading, so Your posts never flashes the chart', () => {
		expect(listUi(feed(hot), 'mine', now)).toEqual({ kind: 'loading' });
		expect(listUi({ source: 'mine', posts: [a], failed: false }, 'top', now)).toEqual({ kind: 'loading' });
	});
});

describe('Home’s shelves', () => {
	const song = (id: string, o: Partial<PostSummary> & { age?: number } = {}) => post(id, { kind: 'song', artist: 'Death Plus', count: 1, ...o });

	it('split the chart, then Earlier, into playlists and mixes, and songs', () => {
		const m = post('MMMMMMMM', { kind: 'mix', age: 2 * day, up: 9 });
		const s1 = song('SSSSSSS1', { age: day, up: 5 });
		const s2 = song('SSSSSSS2', { age: 25 * day, up: 7 });
		const older = post('PPPPPPPP', { age: 30 * day, up: 8 });
		const shelves = homeShelves([older, s2, ...week, m, s1], now);
		// This week: m 8, s1 4... ordered by score, newer first; then Earlier: older (7) , s2 (6)
		expect(shelves.lists.map((p) => p.id)).toEqual([m.id, b.id, a.id, f.id, e.id, d.id, older.id]);
		expect(shelves.songs.map((p) => p.id)).toEqual([s1.id, s2.id]);
	});

	it('are the whole chart when it isn’t this week’s, and keep at most `per` each', () => {
		expect(homeShelves([a, b, c], now).lists.map((p) => p.id)).toEqual([c.id, b.id, a.id]);
		const many = Array.from({ length: 20 }, (_, i) => post(`LLLLLL${String(i).padStart(2, '0')}`, { age: hour * (i + 1) }));
		expect(homeShelves(many, now).lists.length).toBe(12);
		expect(homeShelves(many, now, 5).lists.length).toBe(5);
	});

	it('are empty for no posts', () => {
		expect(homeShelves([], now)).toEqual({ lists: [], songs: [] });
	});
});

describe('votes', () => {
	it('the pill reads the score, this computer’s vote, and your own post as inert', () => {
		expect(votePill(post('AAAAAAAA', { up: 5, down: 2, myVote: 1 }))).toMatchObject({ score: 3, upLit: true, downLit: false, enabled: true, listenFirst: false });
		expect(votePill(post('AAAAAAAA', { mine: true, heard: false }))).toMatchObject({ enabled: false, listenFirst: false });
	});

	it('until the post is heard the arrows that would vote are dimmed, and an earlier vote stays lit to take back', () => {
		const p = post('AAAAAAAA', { heard: false });
		expect(votePill(p)).toMatchObject({ listenFirst: true, upDimmed: true, downDimmed: true });
		expect(votePill({ ...p, myVote: 1 })).toMatchObject({ upLit: true, upDimmed: false, downDimmed: true });
	});

	it('a tap lights the pill at once: up, down, and the other way over', () => {
		const p = post('AAAAAAAA', { up: 3, down: 1 });
		expect(withVote(p, 1)).toMatchObject({ up: 4, down: 1, myVote: 1 });
		expect(withVote(withVote(p, 1), -1)).toMatchObject({ up: 3, down: 2, myVote: -1 });
		expect(withVote(withVote(p, 1), 0)).toMatchObject({ up: 3, down: 1, myVote: 0 });
	});

	it('tapping the lit arrow takes the vote back, and the other arrow moves it over', () => {
		expect(nextVote({ myVote: 0 }, 1)).toBe(1);
		expect(nextVote({ myVote: 1 }, 1)).toBe(0);
		expect(nextVote({ myVote: 1 }, -1)).toBe(-1);
	});

	it('a tap waits for a listen only when it would cast a vote on a post not heard yet', () => {
		expect(needsListen({ myVote: 0, heard: false }, 1)).toBe(true);
		expect(needsListen({ myVote: 1, heard: false }, 1)).toBe(false); // taking it back
		expect(needsListen({ myVote: 1, heard: false }, -1)).toBe(true);
		expect(needsListen({ myVote: 0, heard: true }, 1)).toBe(false);
	});

	it('a vote stored but not counted leaves the total where it was', () => {
		expect(notCounted({ up: 5, down: 0, myVote: 0 }, 1, { up: 5, down: 0 })).toBe(true);
		expect(notCounted({ up: 5, down: 0, myVote: 0 }, 1, { up: 6, down: 0 })).toBe(false);
		expect(notCounted({ up: 5, down: 2, myVote: 0 }, -1, { up: 5, down: 2 })).toBe(true);
		expect(notCounted({ up: 5, down: 2, myVote: 1 }, 1, { up: 5, down: 2 })).toBe(false);
		expect(notCounted({ up: 5, down: 2, myVote: 1 }, 0, { up: 4, down: 2 })).toBe(false);
	});
});

describe('words', () => {
	it('ages read in the largest whole unit, and a clock behind the post is just now', () => {
		expect(ageOf(now, now)).toEqual({ unit: 'now' });
		expect(ageOf(now - 59_000, now)).toEqual({ unit: 'now' });
		expect(ageOf(now - 5 * 60_000, now)).toEqual({ unit: 'minutes', n: 5 });
		expect(ageOf(now - 61 * 60_000, now)).toEqual({ unit: 'hours', n: 1 });
		expect(ageOf(now - 3 * day - hour, now)).toEqual({ unit: 'days', n: 3 });
		expect(ageOf(now + day, now)).toEqual({ unit: 'now' });
		expect(ageText(ageOf(now - 3 * day, now))).toBe('3d');
		expect(ageText(ageOf(now - 3 * day, now), true)).toBe('3 days ago');
		expect(ageText(ageOf(now - day, now), true)).toBe('1 day ago');
		expect(ageText({ unit: 'minutes', n: 5 })).toBe('5m');
		expect(ageText({ unit: 'hours', n: 4 })).toBe('4h');
		expect(ageText({ unit: 'now' })).toBe('just now');
	});

	it('Your posts count whole days left, and nothing when the service didn’t say', () => {
		expect(daysLeft(now + 26 * day + hour, now)).toBe(26);
		expect(daysLeft(now + hour, now)).toBe(0);
		expect(daysLeft(now - day, now)).toBe(0);
		expect(daysLeft(undefined, now)).toBeNull();
	});

	it('say what the post is', () => {
		expect(postFacts(post('AAAAAAAA', { count: 42 }))).toBe('Playlist · 42 songs');
		expect(postFacts(post('AAAAAAAA', { kind: 'mix', count: 1 }))).toBe('Mix · 1 song');
		expect(postFacts(post('AAAAAAAA', { kind: 'song', artist: 'Death Plus' }))).toBe('Song · Death Plus');
		expect(postFacts(post('AAAAAAAA', { kind: 'song' }))).toBe('Song');
	});

	it('a post’s page says its length, or a song’s artist', () => {
		const mins = (n: number) => ({ t: 'x', a: 'y', d: n * 60_000 });
		const open = (o: Partial<Post>): Post => ({ ...post('AAAAAAAA', { count: 3 }), ...o });
		expect(postHeadline(open({ tracks: [mins(40), mins(40), mins(51)] }))).toBe('Playlist · 3 songs · 2 h 11 min');
		expect(postHeadline(open({ tracks: [mins(30), mins(30)] }))).toBe('Playlist · 3 songs · 1 h');
		expect(postHeadline(open({ tracks: [mins(5)] }))).toBe('Playlist · 3 songs · 5 min');
		expect(postHeadline(open({ kind: 'mix', tracks: [{ t: 'x', a: 'y' }] }))).toBe('Mix · 3 songs');
		expect(postHeadline(open({ kind: 'song', artist: 'List artist', track: { t: 'x', a: 'Real artist' } }))).toBe('Real artist');
	});

	it('the poster line drops your own name and adds how long Your posts have left', () => {
		const p = post('AAAAAAAA', { age: 3 * day, expiresAt: now + 26 * day + hour });
		expect(posterLine(p, now)).toBe('Maya · 3d');
		expect(posterLine({ ...p, mine: true }, now)).toBe('3d');
		expect(posterLine({ ...p, mine: true }, now, true)).toBe('3d · Leaves in 26 days');
		expect(posterLine({ ...p, mine: true, expiresAt: now + hour }, now, true)).toBe('3d · Leaves today');
		expect(posterLine({ ...p, mine: true, expiresAt: now + day + hour }, now, true, true)).toBe('3 days ago · Leaves in 1 day');
		expect(posterLine({ ...p, name: '' }, now)).toBe('3d');
	});

	it('covers: a song’s own, or a playlist’s, only from cover hosts', () => {
		const ok = 'https://i.scdn.co/image/a';
		expect(coverUrls({ kind: 'song', art: ok, covers: [] })).toEqual([ok]);
		expect(coverUrls({ kind: 'song', covers: [] })).toEqual([]);
		expect(coverUrls({ kind: 'mix', covers: [ok, 'https://evil.example/x.jpg', 'http://i.scdn.co/x'] })).toEqual([ok]);
	});
});
