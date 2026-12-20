/**
 * Community on this computer as reactive state the screens read (Home's shelves, See all, a post's page): the feed, Your posts, one
 * opened post, votes and heard marks. Plain class with runes; the rules live in chart.ts, rules.ts, client.ts, heard.ts and listen.ts.
 * Ported from the app's `CommunityViewModel.kt` and the web player's `controller.ts` (the list and an open post always agree on a vote).
 *
 * - **Reading needs no Join** (as in the app: a read carries the key only once there is one, so the feed and a post show to anyone),
 *   but everything about *you* does: Your posts, the limits, a vote, a heard mark and a take-down send nothing before Join. A vote
 *   before it says `'join'` (the screen shows its inline Join step).
 * - **The feed** stays on screen while a new one loads; a failure with nothing loaded says so. `load({ ifStale: true })` (a screen
 *   coming back) reloads only after 30 s, or after a vote was sent since, and a clock set back counts as stale.
 * - **Votes** show at once and go back, with one line, if the service refuses. One request per post is out at a time; a tap meanwhile is
 *   sent when it is back. A vote kept but not counted (two from this internet connection already count) says so.
 * - **Listen first:** a vote needs the post heard here (30 s played from the post: `markHeard`, from listen.ts). Until then a tap that
 *   would vote only says why; taking a vote back always goes. A mark is kept at once (heard.ts), then sent once per post, and again
 *   before a vote on that post and on the next load while it waits. A vote whose mark can't go for now isn't sent either.
 * - **`revision`** goes up when posts changed under the lists (a post made, one taken down): the screens reload.
 */
import { communityMessage, CommunityProblem, LISTEN_FIRST, VOTE_NOT_NOW, type CommunityClient } from './client';
import { needsListen, nextVote, notCounted, withVote } from './chart';
import type { HeardBook, HeardStore } from './heard';
import type { Me, Post, PostSummary, Vote } from './rules';

/** A screen coming back reloads only after this long, unless a vote was sent since. */
export const STALE_MS = 30_000;
export const NOT_COUNTED = 'Your vote is saved, but two votes from your internet connection already count on this post.';

export type CommunityDeps = {
	client: Pick<CommunityClient, 'feed' | 'mine' | 'me' | 'post' | 'vote' | 'heard' | 'takeDown'>;
	heard: HeardStore;
	/** This computer's Community key, or null before Join. */
	key: () => Promise<string | null>;
	/** One short line for the listener (a toast). */
	notify: (message: string) => void;
	now?: () => number;
};

/** The post opened on its page. */
export type Opened =
	| { id: string; status: 'loading'; summary: PostSummary | null }
	| { id: string; status: 'ok'; post: Post }
	| { id: string; status: 'gone' }
	| { id: string; status: 'failed'; message: string };

export type VoteTap = 'join' | 'listen' | 'sent' | 'ignored';

export class CommunityState {
	/** null until `ready()` has asked; false before Join. */
	joined = $state<boolean | null>(null);
	/** The feed in the service's order (chart.ts orders it); null until one loads. */
	feed = $state<PostSummary[] | null>(null);
	feedFailed = $state(false);
	feedLoading = $state(false);
	/** Your posts, newest first; null until they load. */
	mine = $state<PostSummary[] | null>(null);
	mineFailed = $state(false);
	/** The posting limits left; null until `loadMe`. */
	me = $state<Me | null>(null);
	/** The post on its page. */
	post = $state<Opened | null>(null);
	/** Community can't be used right now: switched off, or Stash is offline. Cleared by the next answer. */
	unavailable = $state<'off' | 'offline' | null>(null);
	/** Goes up when posts changed under the lists: the screens reload. */
	revision = $state(0);

	private readonly now: () => number;
	private heardBook: HeardBook = {};
	private readonly heardFlights = new Map<string, Promise<'sent' | 'dropped' | 'retry'>>();
	private heardRound: Promise<void> | null = null;
	private loadingFeed: Promise<void> | null = null;
	private loadingMine: Promise<void> | null = null;
	private feedSeq = 0;
	private openSeq = 0;
	/** When the feed on screen was asked for, and when the last vote was sent. */
	private loadedAt = 0;
	private lastVoteAt = 0;
	/** Post id -> the vote last asked for, while a request for that post is out. */
	private readonly voting = new Map<string, Vote>();

	constructor(private readonly deps: CommunityDeps) {
		this.now = deps.now ?? Date.now;
	}

	/** Whether this computer has joined (asked of the core, which keeps the key). Every call that sends anything waits for it. */
	async ready(): Promise<boolean> {
		let key: string | null = null;
		try {
			key = await this.deps.key();
		} catch {
			key = null;
		}
		this.joined = !!key;
		if (key) this.heardBook = this.deps.heard.read(this.now());
		return !!key;
	}

	// ---- reading

	/** A post as the screens show it: heard by the service or by this computer's own mark, with a vote still on its way laid over it. */
	private shown<T extends PostSummary>(p: T): T {
		const q = p.heard || this.heardBook[p.id] ? { ...p, heard: true } : p;
		const v = this.voting.get(p.id);
		return v === undefined ? q : withVote(q, v);
	}

	private problem(e: unknown) {
		const code = e instanceof CommunityProblem ? e.code : null;
		if (code === 'off' || code === 'offline') this.unavailable = code;
	}

	/**
	 * Loads the feed. `ifStale`: only when the last load is over 30 s old or a vote was sent since (a screen coming back), and then a
	 * failure stays quiet. A load asked while one is out is that one.
	 */
	async load(opts: { ifStale?: boolean } = {}): Promise<void> {
		await this.ready();
		if (this.loadingFeed) return this.loadingFeed;
		const age = this.now() - this.loadedAt;
		const fresh = age >= 0 && age < STALE_MS;
		const votedSince = this.lastVoteAt > 0 && this.lastVoteAt >= this.loadedAt;
		if (opts.ifStale && this.feed && fresh && !votedSince) return;
		const mine = ++this.feedSeq;
		// When it was asked, not answered: a vote made during a slow load then counts as newer.
		const asked = this.now();
		this.feedLoading = true;
		void this.sendHeard(); // marks still waiting go again
		const run: Promise<void> = (async () => {
			try {
				const posts = await this.deps.client.feed();
				if (mine !== this.feedSeq) return;
				this.loadedAt = asked;
				this.unavailable = null;
				this.feed = posts.map((p) => this.shown(p));
				this.feedFailed = false;
			} catch (e) {
				if (mine !== this.feedSeq) return;
				this.problem(e);
				this.feedFailed = this.feed === null;
				// The list on screen stays; a refresh someone asked for says it didn't work, a quiet reload doesn't.
				if (this.feed && !opts.ifStale && !this.unavailable) this.deps.notify('Couldn’t refresh Community. Try again.');
			} finally {
				if (mine === this.feedSeq) this.feedLoading = false;
			}
		})().finally(() => {
			if (this.loadingFeed === run) this.loadingFeed = null;
		});
		this.loadingFeed = run;
		return run;
	}

	/** Loads Your posts. */
	async loadMine(): Promise<void> {
		if (!(await this.ready())) return;
		if (this.loadingMine) return this.loadingMine;
		const run: Promise<void> = (async () => {
			try {
				const posts = await this.deps.client.mine();
				this.unavailable = null;
				this.mine = posts.map((p) => this.shown(p));
				this.mineFailed = false;
			} catch (e) {
				this.problem(e);
				this.mineFailed = this.mine === null;
			}
		})().finally(() => (this.loadingMine = null));
		this.loadingMine = run;
		return run;
	}

	/** Loads the posting limits left (`/me`). */
	async loadMe(): Promise<void> {
		if (!(await this.ready())) return;
		try {
			this.me = await this.deps.client.me();
		} catch (e) {
			this.problem(e);
		}
	}

	/** Opens one post (its songs). The feed's row, when it has one, shows while the songs load. */
	async open(id: string): Promise<void> {
		const mine = ++this.openSeq;
		const summary = this.feed?.find((p) => p.id === id) ?? this.mine?.find((p) => p.id === id) ?? null;
		this.post = { id, status: 'loading', summary };
		await this.ready();
		if (mine !== this.openSeq) return;
		void this.sendHeard();
		try {
			const post = await this.deps.client.post(id);
			if (mine !== this.openSeq) return;
			this.unavailable = null;
			this.post = { id, status: 'ok', post: this.shown(post) };
		} catch (e) {
			if (mine !== this.openSeq) return;
			this.problem(e);
			this.post = e instanceof CommunityProblem && e.code === 'gone' ? { id, status: 'gone' } : { id, status: 'failed', message: communityMessage(e) };
		}
	}

	/** Leaves the post's page. */
	close(): void {
		this.openSeq++;
		this.post = null;
	}

	/** The post as the screens show it now: the open one, else its row in the feed or Your posts. */
	private current(id: string): PostSummary | null {
		const o = this.post;
		if (o?.id === id && o.status === 'ok') return o.post;
		return this.feed?.find((p) => p.id === id) ?? this.mine?.find((p) => p.id === id) ?? null;
	}

	private patch(id: string, change: <T extends PostSummary>(p: T) => T) {
		if (this.feed?.some((p) => p.id === id)) this.feed = this.feed.map((p) => (p.id === id ? change(p) : p));
		if (this.mine?.some((p) => p.id === id)) this.mine = this.mine.map((p) => (p.id === id ? change(p) : p));
		const o = this.post;
		if (o?.id === id && o.status === 'ok') this.post = { ...o, post: change(o.post) };
	}

	/** A post the service says is gone: off every list, and "no longer available" when it is the open one. */
	private dropGone(id: string) {
		if (this.feed) this.feed = this.feed.filter((p) => p.id !== id);
		if (this.mine) this.mine = this.mine.filter((p) => p.id !== id);
		if (this.post?.id === id) this.post = { id, status: 'gone' };
	}

	// ---- heard marks

	/** Whether this computer has heard the post (30 s played from it). */
	isHeard(id: string): boolean {
		return !!this.heardBook[id];
	}

	private changeHeard(change: (b: HeardBook) => HeardBook) {
		this.heardBook = change(this.deps.heard.read(this.now()));
		this.deps.heard.write(this.heardBook);
	}

	/**
	 * Sends `id`'s mark if it still waits, or waits for the request already out for it. Sent or dropped, it stops waiting; otherwise
	 * ('retry': offline, busy) it waits for the next round. Never throws.
	 */
	private sendHeardOne(id: string): Promise<'sent' | 'dropped' | 'retry'> {
		const out = this.heardFlights.get(id);
		if (out) return out;
		if (!this.heardBook[id]?.waiting) return Promise.resolve('sent');
		const run = (async () => {
			const r = await this.deps.client.heard(id).catch(() => 'retry' as const);
			if (r === 'sent' || r === 'dropped') this.changeHeard((b) => (b[id] ? { ...b, [id]: { ...b[id]!, waiting: false } } : b));
			return r;
		})().finally(() => this.heardFlights.delete(id));
		this.heardFlights.set(id, run);
		return run;
	}

	/** Sends the marks still waiting, one post after another; a failure ends the round and they wait for the next. */
	private sendHeard(): Promise<void> {
		if (!this.joined) return Promise.resolve();
		return (this.heardRound ??= (async () => {
			for (const id of Object.keys(this.heardBook)) {
				if (!this.heardBook[id]?.waiting) continue;
				if ((await this.sendHeardOne(id)) === 'retry') return;
			}
		})().finally(() => (this.heardRound = null)));
	}

	/** 30 s of the post played from it (listen.ts): kept here at once, which wakes its vote, then sent. Joined only; never your own post. */
	markHeard(id: string): void {
		if (!this.joined || this.heardBook[id] || this.current(id)?.mine) return;
		this.changeHeard((b) => (b[id] ? b : { ...b, [id]: { at: this.now(), waiting: true } }));
		this.patch(id, (p) => ({ ...p, heard: true }));
		void this.sendHeardOne(id);
	}

	// ---- votes

	/**
	 * Up (1) or down (-1) on a post; tapping your vote again takes it back. Shown at once. `'join'`: this computer hasn't joined, nothing
	 * is sent (the screen offers Join). `'listen'`: the post isn't heard yet, so a tap that would vote only says why.
	 */
	vote(id: string, tapped: 1 | -1): VoteTap {
		const cur = this.current(id);
		if (!cur || cur.mine) return 'ignored';
		if (!this.joined) return 'join';
		if (needsListen(cur, tapped)) {
			this.deps.notify(LISTEN_FIRST);
			return 'listen';
		}
		const value = nextVote(cur, tapped);
		this.patch(id, (p) => withVote(p, value));
		this.lastVoteAt = this.now();
		const out = this.voting.has(id);
		this.voting.set(id, value);
		if (!out) void this.send(id, { up: cur.up, down: cur.down, myVote: cur.myVote });
		return 'sent'; // when one is out already, the request that's out sends this one when it's back
	}

	/** Sends the vote asked for on `id` until the newest one is in. `confirmed` is what the service last said. */
	private async send(id: string, confirmed: { up: number; down: number; myVote: Vote }): Promise<void> {
		try {
			for (;;) {
				const sent = this.voting.get(id)!;
				// Its heard mark goes first if it still waits: a service that wants a listen before a vote must have it. When it can't go
				// for now, neither does the vote (the service would refuse it, though the listen is real): the mark keeps waiting.
				if (sent !== 0 && this.heardBook[id]?.waiting && (await this.sendHeardOne(id)) === 'retry') {
					this.patch(id, (p) => ({ ...p, ...confirmed }));
					this.deps.notify(VOTE_NOT_NOW);
					return;
				}
				let r: Awaited<ReturnType<CommunityClient['vote']>>;
				try {
					r = await this.deps.client.vote(id, sent);
				} catch (e) {
					this.patch(id, (p) => ({ ...p, ...confirmed }));
					if (e instanceof CommunityProblem && e.code === 'listen_first') {
						// The service has no listen on record: the post is not heard here either, and its vote dims again.
						this.changeHeard(({ [id]: _, ...rest }) => rest);
						this.patch(id, (p) => ({ ...p, heard: false }));
					}
					this.problem(e);
					this.deps.notify(communityMessage(e));
					if (e instanceof CommunityProblem && e.code === 'gone') this.dropGone(id);
					return;
				}
				const quiet = !notCounted(confirmed, sent, r);
				confirmed = { up: r.up, down: r.down, myVote: r.myVote };
				if (this.voting.get(id) === sent) {
					this.patch(id, (p) => ({ ...p, ...confirmed }));
					if (!quiet) this.deps.notify(NOT_COUNTED);
					return;
				}
			}
		} finally {
			this.voting.delete(id);
		}
	}

	// ---- posts

	/** A post was made (PostDialog.svelte): the lists reload. A load already out may have been answered before the post, so it is dropped. */
	posted(): void {
		this.feedSeq++;
		this.loadingFeed = null;
		this.feedLoading = false;
		this.loadedAt = 0;
		this.me = null;
		this.revision++;
	}

	/** Takes your own post down. True when it is gone (a post already gone counts as done). */
	async takeDown(id: string): Promise<boolean> {
		if (!(await this.ready())) return false;
		try {
			await this.deps.client.takeDown(id);
		} catch (e) {
			this.problem(e);
			this.deps.notify(communityMessage(e));
			return false;
		}
		this.dropGone(id);
		this.revision++;
		return true;
	}

	/** Settles every vote and heard mark on its way (tests). */
	async idle(): Promise<void> {
		while (this.voting.size || this.loadingFeed || this.loadingMine || this.heardRound || this.heardFlights.size) {
			await this.loadingFeed;
			await this.loadingMine;
			await this.heardRound;
			await Promise.all(this.heardFlights.values());
			await new Promise((r) => setTimeout(r, 1));
		}
	}
}

