import { describe, expect, it } from 'vitest';
import { CommunityProblem, LISTEN_FIRST, VOTE_NOT_NOW, type CommunityCode, type HeardSend } from './client';
import { CommunityState, NOT_COUNTED, STALE_MS, type CommunityDeps } from './community.svelte';
import { createHeardStore, memoryKeyValue } from './heard';
import type { Post, PostSummary, VoteResult } from './rules';

const KEY = 'k'.repeat(43);
const A = 'AAAAAAAA';
const B = 'BBBBBBBB';
const post = (id: string, o: Partial<PostSummary> = {}): PostSummary => ({ id, kind: 'playlist', title: `t${id}`, name: 'Maya', count: 4, covers: [], createdAt: 1_790_000_000_000, up: 3, down: 1, myVote: 0, mine: false, heard: true, hidden: false, ...o });

/** A deferred answer the test settles by hand. */
function later<T>() {
	let ok!: (v: T) => void;
	let no!: (e: unknown) => void;
	const p = new Promise<T>((a, b) => ((ok = a), (no = b)));
	return { p, ok, no };
}

function rig(o: { key?: string | null; feed?: PostSummary[] } = {}) {
	let clock = 1_000_000;
	const notes: string[] = [];
	const asked: string[] = [];
	const feeds: PostSummary[][] = [o.feed ?? [post(A), post(B)]];
	/** What vote() answers: a function of the call, or a deferred. */
	let onVote: (id: string, value: number) => Promise<VoteResult> = async (_id, value) => ({ up: 3 + (value === 1 ? 1 : 0), down: 1, myVote: value as VoteResult['myVote'] });
	let onHeard: (id: string) => Promise<HeardSend> = async () => 'sent';
	let onFeed: () => Promise<PostSummary[]> = async () => feeds[Math.min(asked.filter((a) => a === 'feed').length - 1, feeds.length - 1)]!;
	let onPost: (id: string) => Promise<Post> = async (id) => ({ ...post(id), tracks: [{ t: 's', a: 'a' }] });
	let onTakeDown: (id: string) => Promise<void> = async () => {};
	const store = createHeardStore(memoryKeyValue());
	const deps: CommunityDeps = {
		client: {
			feed: () => (asked.push('feed'), onFeed()),
			mine: async () => (asked.push('mine'), [post(A, { mine: true, hidden: false, expiresAt: clock + 86_400_000 })]),
			me: async () => ({ postsLeftToday: 3, spotsFree: 20, blocked: false }),
			post: (id) => (asked.push(`post ${id}`), onPost(id)),
			vote: (id, value) => (asked.push(`vote ${id} ${value}`), onVote(id, value)),
			heard: (id) => (asked.push(`heard ${id}`), onHeard(id)),
			takeDown: (id) => (asked.push(`takeDown ${id}`), onTakeDown(id))
		},
		heard: store,
		key: async () => (o.key === undefined ? KEY : o.key),
		notify: (t) => notes.push(t),
		now: () => clock
	};
	const state = new CommunityState(deps);
	return {
		state,
		store,
		notes,
		asked,
		tick: (ms: number) => void (clock += ms),
		setClock: (t: number) => void (clock = t),
		on: {
			vote: (f: typeof onVote) => void (onVote = f),
			heard: (f: typeof onHeard) => void (onHeard = f),
			feed: (f: typeof onFeed) => void (onFeed = f),
			post: (f: typeof onPost) => void (onPost = f),
			takeDown: (f: typeof onTakeDown) => void (onTakeDown = f)
		}
	};
}
const refused = (code: CommunityCode) => Promise.reject(new CommunityProblem(code));
const find = (r: ReturnType<typeof rig>, id: string) => r.state.feed!.find((p) => p.id === id)!;

describe('joining comes first', () => {
	it('before Join the feed and a post can be read, but nothing about you is asked: Your posts, limits, marks', async () => {
		const r = rig({ key: null });
		await r.state.load();
		await r.state.open(A);
		expect(r.asked).toEqual(['feed', `post ${A}`]);
		expect(r.state.joined).toBe(false);
		await r.state.loadMine();
		await r.state.loadMe();
		r.state.markHeard(A);
		expect(await r.state.takeDown(A)).toBe(false);
		await r.state.idle();
		expect(r.asked).toEqual(['feed', `post ${A}`]);
		expect(r.state.mine).toBeNull();
		expect(r.state.me).toBeNull();
		expect(r.state.isHeard(A)).toBe(false);
	});

	it('a vote before Join says so and sends nothing', async () => {
		const r = rig({ key: null });
		await r.state.load();
		expect(r.state.vote(A, 1)).toBe('join');
		expect(r.asked).toEqual(['feed']);
		expect(find(r, A).myVote).toBe(0);
		expect(r.notes).toEqual([]);
	});

	it('joining later wakes it: the next vote goes', async () => {
		let key: string | null = null;
		const r = rig({ key: null });
		(r.state as unknown as { deps: CommunityDeps }).deps.key = async () => key;
		await r.state.load();
		expect(r.state.vote(A, 1)).toBe('join');
		key = KEY;
		await r.state.load();
		expect(r.state.joined).toBe(true);
		expect(r.state.vote(A, 1)).toBe('sent');
		await r.state.idle();
	});
});

describe('the feed', () => {
	it('loads once joined, and a failure with nothing loaded says so', async () => {
		const r = rig();
		await r.state.load();
		expect(r.state.feed!.map((p) => p.id)).toEqual([A, B]);
		expect(r.state.joined).toBe(true);
		const bad = rig();
		bad.on.feed(() => refused('unavailable'));
		await bad.state.load();
		expect(bad.state.feed).toBeNull();
		expect(bad.state.feedFailed).toBe(true);
		expect(bad.notes).toEqual([]);
	});

	it('stays on screen while a new one loads or fails; only a refresh somebody asked for says it failed', async () => {
		const r = rig();
		await r.state.load();
		r.on.feed(() => refused('unavailable'));
		await r.state.load({ ifStale: true });
		expect(r.notes).toEqual([]);
		r.tick(STALE_MS);
		await r.state.load({ ifStale: true });
		expect(r.notes).toEqual([]); // a quiet reload stays quiet
		await r.state.load();
		expect(r.notes).toEqual(['Couldn’t refresh Community. Try again.']);
		expect(r.state.feed!.length).toBe(2);
		expect(r.state.feedFailed).toBe(false);
	});

	it('a load asked while one is out is that one', async () => {
		const r = rig();
		const slow = later<PostSummary[]>();
		r.on.feed(() => slow.p);
		const one = r.state.load();
		const two = r.state.load();
		await Promise.resolve();
		slow.ok([post(A)]);
		await Promise.all([one, two]);
		expect(r.asked.filter((a) => a === 'feed').length).toBe(1);
	});

	it('the staleness rule: fresh for 30 s, then reloaded; a vote sent since reloads it; a clock set back counts as stale', async () => {
		const r = rig();
		await r.state.load({ ifStale: true });
		r.tick(STALE_MS - 1);
		await r.state.load({ ifStale: true });
		expect(r.asked.filter((a) => a === 'feed').length).toBe(1);
		r.tick(1);
		await r.state.load({ ifStale: true });
		expect(r.asked.filter((a) => a === 'feed').length).toBe(2);
		// a vote since the last load
		r.state.vote(A, 1);
		await r.state.idle();
		r.tick(10);
		await r.state.load({ ifStale: true });
		expect(r.asked.filter((a) => a === 'feed').length).toBe(3);
		// the clock set back
		r.setClock(1_000);
		await r.state.load({ ifStale: true });
		expect(r.asked.filter((a) => a === 'feed').length).toBe(4);
	});
});

describe('votes', () => {
	it('show at once, then take the service’s counts', async () => {
		const r = rig();
		await r.state.load();
		const answer = later<VoteResult>();
		r.on.vote(() => answer.p);
		expect(r.state.vote(A, 1)).toBe('sent');
		expect(find(r, A)).toMatchObject({ up: 4, down: 1, myVote: 1 }); // before any answer
		answer.ok({ up: 9, down: 2, myVote: 1 });
		await r.state.idle();
		expect(find(r, A)).toMatchObject({ up: 9, down: 2, myVote: 1 });
		expect(r.notes).toEqual([]);
		// tapping it again takes it back
		r.on.vote(async (_id, v) => ({ up: 8, down: 2, myVote: v as 0 }));
		r.state.vote(A, 1);
		expect(find(r, A).myVote).toBe(0);
		await r.state.idle();
		expect(r.asked.at(-1)).toBe(`vote ${A} 0`);
	});

	it('go back with one line when the service refuses', async () => {
		const r = rig();
		await r.state.load();
		r.on.vote(() => refused('blocked'));
		r.state.vote(A, -1);
		expect(find(r, A)).toMatchObject({ down: 2, myVote: -1 });
		await r.state.idle();
		expect(find(r, A)).toMatchObject({ up: 3, down: 1, myVote: 0 });
		expect(r.notes).toEqual(['You can’t post or vote in Community.']);
	});

	it('go back when the core can’t be reached, and say so', async () => {
		const r = rig();
		await r.state.load();
		r.on.vote(() => refused('unavailable'));
		r.state.vote(B, 1);
		await r.state.idle();
		expect(find(r, B).myVote).toBe(0);
		expect(r.notes).toEqual(['Couldn’t reach Community. Try again.']);
		expect(r.state.unavailable).toBeNull();
		r.on.vote(() => refused('offline'));
		r.state.vote(B, 1);
		await r.state.idle();
		expect(r.state.unavailable).toBe('offline');
	});

	it('one request per post is out at a time: taps meanwhile send only the newest, once it is back', async () => {
		const r = rig();
		await r.state.load();
		const first = later<VoteResult>();
		let calls = 0;
		r.on.vote((_id, v) => (++calls === 1 ? first.p : Promise.resolve({ up: 3, down: 2, myVote: v as -1 })));
		r.state.vote(A, 1);
		r.state.vote(A, 1); // takes it back
		r.state.vote(A, -1); // and moves it over
		expect(r.asked.filter((a) => a.startsWith('vote'))).toEqual([`vote ${A} 1`]);
		expect(find(r, A)).toMatchObject({ up: 3, down: 2, myVote: -1 });
		first.ok({ up: 4, down: 1, myVote: 1 });
		await r.state.idle();
		expect(r.asked.filter((a) => a.startsWith('vote'))).toEqual([`vote ${A} 1`, `vote ${A} -1`]);
		expect(find(r, A)).toMatchObject({ up: 3, down: 2, myVote: -1 });
	});

	it('another post’s vote isn’t held up by a post’s request', async () => {
		const r = rig();
		await r.state.load();
		r.on.vote((id) => (id === A ? new Promise(() => {}) : Promise.resolve({ up: 4, down: 1, myVote: 1 })));
		r.state.vote(A, 1);
		r.state.vote(B, 1);
		await new Promise((x) => setTimeout(x, 5));
		expect(find(r, B)).toMatchObject({ up: 4, myVote: 1 });
		expect(r.asked.filter((a) => a.startsWith('vote')).length).toBe(2);
	});

	it('a list arriving while a vote is out keeps that vote lit', async () => {
		const r = rig();
		await r.state.load();
		const answer = later<VoteResult>();
		r.on.vote(() => answer.p);
		r.state.vote(A, 1);
		await r.state.load();
		expect(find(r, A)).toMatchObject({ up: 4, myVote: 1 });
		answer.ok({ up: 4, down: 1, myVote: 1 });
		await r.state.idle();
	});

	it('a vote kept but not counted keeps its arrow and says why', async () => {
		const r = rig();
		await r.state.load();
		r.on.vote(async () => ({ up: 3, down: 1, myVote: 1 })); // two from this connection already count
		r.state.vote(A, 1);
		await r.state.idle();
		expect(find(r, A).myVote).toBe(1);
		expect(r.notes).toEqual([NOT_COUNTED]);
	});

	it('your own post takes no vote', async () => {
		const r = rig({ feed: [post(A, { mine: true })] });
		await r.state.load();
		expect(r.state.vote(A, 1)).toBe('ignored');
		expect(r.state.vote('ZZZZZZZZ', 1)).toBe('ignored');
		expect(r.asked.filter((a) => a.startsWith('vote'))).toEqual([]);
	});

	it('a post gone meanwhile leaves the list, and an open one says so', async () => {
		const r = rig();
		await r.state.load();
		await r.state.open(A);
		r.on.vote(() => refused('gone'));
		r.state.vote(A, 1);
		await r.state.idle();
		expect(r.state.feed!.map((p) => p.id)).toEqual([B]);
		expect(r.state.post).toEqual({ id: A, status: 'gone' });
		expect(r.notes).toEqual(['This post is no longer available.']);
	});

	it('the list and an opened post agree on a vote', async () => {
		const r = rig();
		await r.state.load();
		await r.state.open(A);
		r.state.vote(A, 1);
		const open = r.state.post!;
		expect(open.status === 'ok' && open.post.myVote).toBe(1);
		expect(find(r, A).myVote).toBe(1);
		await r.state.idle();
	});
});

describe('listen first', () => {
	it('a post not heard here takes no vote: one line says why; the arrow and the count stay', async () => {
		const r = rig({ feed: [post(A, { heard: false })] });
		await r.state.load();
		expect(r.state.vote(A, 1)).toBe('listen');
		expect(r.notes).toEqual([LISTEN_FIRST]);
		expect(find(r, A)).toMatchObject({ up: 3, myVote: 0, heard: false });
		expect(r.asked.filter((a) => a.startsWith('vote'))).toEqual([]);
	});

	it('taking an earlier vote back always goes, heard or not', async () => {
		const r = rig({ feed: [post(A, { heard: false, myVote: 1, up: 4 })] });
		await r.state.load();
		r.on.vote(async () => ({ up: 3, down: 1, myVote: 0 }));
		expect(r.state.vote(A, 1)).toBe('sent');
		await r.state.idle();
		expect(r.asked).toContain(`vote ${A} 0`);
		expect(r.notes).toEqual([]);
	});

	it('30 s played wakes it on the list and the open post; the mark is kept at once, then sent once', async () => {
		const r = rig({ feed: [post(A, { heard: false })] });
		await r.state.load();
		await r.state.open(A);
		r.on.post(async () => ({ ...post(A, { heard: false }), tracks: [{ t: 's', a: 'a' }] }));
		r.state.markHeard(A);
		expect(find(r, A).heard).toBe(true);
		expect(r.store.read(1_000_000)[A]).toEqual({ at: 1_000_000, waiting: true });
		expect(r.state.isHeard(A)).toBe(true);
		await r.state.idle();
		expect(r.asked.filter((a) => a.startsWith('heard'))).toEqual([`heard ${A}`]);
		expect(r.store.read(1_000_000)[A]!.waiting).toBe(false);
		r.state.markHeard(A); // again: nothing more
		await r.state.idle();
		expect(r.asked.filter((a) => a.startsWith('heard')).length).toBe(1);
		expect(r.state.vote(A, 1)).toBe('sent');
		await r.state.idle();
	});

	it('a mark that could not go (offline, busy) keeps waiting and goes again with the next load', async () => {
		const r = rig({ feed: [post(A, { heard: false })] });
		await r.state.load();
		r.on.heard(async () => 'retry');
		r.state.markHeard(A);
		await r.state.idle();
		expect(r.store.read(1_000_000)[A]!.waiting).toBe(true);
		r.on.heard(async () => 'sent');
		await r.state.load();
		await r.state.idle();
		expect(r.store.read(1_000_000)[A]!.waiting).toBe(false);
		expect(r.asked.filter((a) => a.startsWith('heard')).length).toBe(2);
	});

	it('the next session shows a post heard here even when the service’s list doesn’t say so yet', async () => {
		const first = rig({ feed: [post(A, { heard: false })] });
		await first.state.load();
		first.on.heard(async () => 'retry');
		first.state.markHeard(A);
		await first.state.idle();
		const marks = first.store.read(1_000_000);
		const second = rig({ feed: [post(A, { heard: false })] });
		second.store.write(marks);
		await second.state.load();
		expect(find(second, A).heard).toBe(true);
	});

	it('a gone post’s mark is never sent again, and your own post is never marked', async () => {
		const r = rig({ feed: [post(A, { heard: false }), post(B, { mine: true })] });
		await r.state.load();
		r.on.heard(async () => 'dropped');
		r.state.markHeard(A);
		r.state.markHeard(B);
		await r.state.idle();
		expect(r.asked.filter((a) => a.startsWith('heard'))).toEqual([`heard ${A}`]);
		await r.state.load();
		await r.state.idle();
		expect(r.asked.filter((a) => a.startsWith('heard')).length).toBe(1);
	});

	it('a vote sends its post’s waiting mark first', async () => {
		const r = rig({ feed: [post(A, { heard: false })] });
		await r.state.load();
		const mark = later<HeardSend>();
		r.on.heard(() => mark.p);
		r.state.markHeard(A);
		r.state.vote(A, 1);
		await new Promise((x) => setTimeout(x, 5));
		expect(r.asked.filter((a) => a.startsWith('vote'))).toEqual([]); // waits for the mark
		mark.ok('sent');
		await r.state.idle();
		expect(r.asked.filter((a) => a.startsWith('heard') || a.startsWith('vote'))).toEqual([`heard ${A}`, `vote ${A} 1`]);
	});

	it('a vote whose mark can’t go yet isn’t sent either: the vote is as it was, the line says try again, the mark keeps waiting', async () => {
		const r = rig({ feed: [post(A, { heard: false })] });
		await r.state.load();
		r.on.heard(async () => 'retry');
		r.state.markHeard(A);
		await r.state.idle();
		r.state.vote(A, 1);
		await r.state.idle();
		expect(r.asked.filter((a) => a.startsWith('vote'))).toEqual([]);
		expect(find(r, A)).toMatchObject({ myVote: 0, up: 3, heard: true });
		expect(r.notes).toEqual([VOTE_NOT_NOW]);
		expect(r.store.read(1_000_000)[A]!.waiting).toBe(true);
	});

	it('a vote answered listen_first dims the post again and says why', async () => {
		const r = rig({ feed: [post(A, { heard: false })] });
		await r.state.load();
		r.state.markHeard(A);
		await r.state.idle(); // the mark went
		r.on.vote(() => refused('listen_first'));
		r.state.vote(A, 1);
		await r.state.idle();
		expect(find(r, A)).toMatchObject({ heard: false, myVote: 0, up: 3 });
		expect(r.notes).toEqual([LISTEN_FIRST]);
		expect(r.state.isHeard(A)).toBe(false);
	});
});

describe('an opened post', () => {
	it('shows its row while the songs load, then the post', async () => {
		const r = rig();
		await r.state.load();
		const slow = later<Post>();
		r.on.post(() => slow.p);
		const opening = r.state.open(A);
		await Promise.resolve();
		await Promise.resolve();
		expect(r.state.post).toMatchObject({ id: A, status: 'loading', summary: { id: A } });
		slow.ok({ ...post(A), tracks: [{ t: 's', a: 'a' }] });
		await opening;
		expect(r.state.post).toMatchObject({ id: A, status: 'ok' });
	});

	it('gone, or a failure with its line; a later open wins over an earlier slow one', async () => {
		const r = rig();
		r.on.post(() => refused('gone'));
		await r.state.open(A);
		expect(r.state.post).toEqual({ id: A, status: 'gone' });
		r.on.post(() => refused('unavailable'));
		await r.state.open(A);
		expect(r.state.post).toEqual({ id: A, status: 'failed', message: 'Couldn’t reach Community. Try again.' });
		const slow = later<Post>();
		r.on.post((id) => (id === A ? slow.p : Promise.resolve({ ...post(B), tracks: [{ t: 's', a: 'a' }] })));
		const first = r.state.open(A);
		await r.state.open(B);
		slow.ok({ ...post(A), tracks: [{ t: 's', a: 'a' }] });
		await first;
		expect(r.state.post).toMatchObject({ id: B, status: 'ok' });
		r.state.close();
		expect(r.state.post).toBeNull();
	});
});

describe('your posts and the rest', () => {
	it('Your posts load with when they leave; the posting limits too', async () => {
		const r = rig();
		await r.state.loadMine();
		expect(r.state.mine).toHaveLength(1);
		expect(r.state.mine![0]!.expiresAt).toBeGreaterThan(0);
		await r.state.loadMe();
		expect(r.state.me).toEqual({ postsLeftToday: 3, spotsFree: 20, blocked: false });
	});

	it('taking a post down removes it everywhere and raises the revision; a refusal says why and changes nothing', async () => {
		const r = rig();
		await r.state.load();
		await r.state.loadMine();
		const was = r.state.revision;
		expect(await r.state.takeDown(A)).toBe(true);
		expect(r.state.feed!.map((p) => p.id)).toEqual([B]);
		expect(r.state.mine).toEqual([]);
		expect(r.state.revision).toBe(was + 1);
		r.on.takeDown(() => refused('not_yours'));
		expect(await r.state.takeDown(B)).toBe(false);
		expect(r.state.feed!.map((p) => p.id)).toEqual([B]);
		expect(r.notes).toEqual(['That post isn’t yours.']);
		expect(r.state.revision).toBe(was + 1);
	});

	it('a post made has a fresh feed reload, and drops one asked for before it', async () => {
		const r = rig({ feed: [post(A)] });
		await r.state.load();
		const old = later<PostSummary[]>();
		r.on.feed(() => old.p);
		const before = r.state.load();
		r.state.posted();
		r.on.feed(async () => [post(B), post(A)]);
		await r.state.load({ ifStale: true });
		old.ok([post(A)]);
		await before;
		expect(r.state.feed?.map((p) => p.id)).toEqual([B, A]);
		expect(r.state.feedLoading).toBe(false);
	});

	it('a post made raises the revision', () => {
		const r = rig();
		r.state.posted();
		expect(r.state.revision).toBe(1);
	});
});
