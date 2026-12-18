/**
 * Posting to Community, from the pick to the post: the state PostDialog.svelte draws (the app's `PostComposerViewModel` and
 * `CommunityPosting`). Plain class with runes; the app's own parts come in as `deps` (posting.svelte.ts wires them).
 *
 * - **Join first:** with no Community key the confirm step asks to join, then carries on with the same post. Nothing is sent before.
 * - **Never twice:** one send at a time, and the dialog stays open while it is out. A send whose answer never came may still have gone
 *   up, so Your posts is looked at before the same thing is sent again, also when the dialog was closed and opened in between.
 */
import { communityMessage, CommunityProblem, type CommunityClient } from './client';
import { newPost, postedAlready, type Draft, type Drafted } from './post-draft';
import { MAX_NAME, type Me } from './rules';
import { cut } from '../share/rules';

/** Where the post was asked for: the picker (Community, Home), or the menu of the thing itself. */
export type From = 'pick' | 'menu';
export type Step =
	| { at: 'closed' }
	| { at: 'pick' }
	| { at: 'loading' }
	| { at: 'problem'; message: string }
	/** This computer hasn't joined: the post waits for Join. */
	| { at: 'join'; draft: Draft }
	| { at: 'ready'; draft: Draft };

export type ComposerDeps<T> = {
	client: Pick<CommunityClient, 'create' | 'me' | 'mine'>;
	/** This computer's Community key, or null before Join. Rejects when the core can't say. */
	key: () => Promise<string | null>;
	draft: (target: T) => Promise<Drafted>;
	/** "Show my name as", kept on this computer ('' when never given). */
	name: () => string;
	setName: (name: string) => void;
	/** The post is up. */
	posted: (id: string, from: From) => void;
	now?: () => number;
};

export class PostComposer<T> {
	step = $state.raw<Step>({ at: 'closed' });
	/** The name it posts under; '' asks for one. */
	name = $state('');
	/** The limits left; null until they arrive, or when they can't be read. */
	me = $state.raw<Me | null>(null);
	posting = $state(false);
	error = $state<string | null>(null);
	/** 20 posts are up: offers Your posts. */
	seeMyPosts = $state(false);

	private seq = 0;
	private from: From = 'menu';
	/** Posts whose answer never came, by what they were: when each was first sent. */
	private readonly unsure = new Map<string, number>();

	constructor(private readonly deps: ComposerDeps<T>) {}

	get open(): boolean {
		return this.step.at !== 'closed';
	}

	/** Opens the picker. */
	pick(): void {
		if (this.posting) return;
		this.seq++;
		this.from = 'pick';
		this.step = { at: 'pick' };
	}

	/** Opens the confirm step for `target`. */
	async post(target: T, from: From = 'menu'): Promise<void> {
		if (this.posting) return;
		const mine = ++this.seq;
		this.from = from;
		this.me = null;
		this.error = null;
		this.seeMyPosts = false;
		this.step = { at: 'loading' };
		try {
			const [made, key] = await Promise.all([this.deps.draft(target), this.deps.key()]);
			if (mine !== this.seq) return;
			if ('problem' in made) {
				this.step = { at: 'problem', message: made.problem };
				return;
			}
			this.name = this.deps.name();
			if (key) this.ready(made.draft);
			else this.step = { at: 'join', draft: made.draft };
		} catch {
			if (mine === this.seq) this.step = { at: 'problem', message: 'Something went wrong. Try again.' };
		}
	}

	private ready(draft: Draft): void {
		this.step = { at: 'ready', draft };
		this.readLimits();
	}

	private readLimits(): void {
		const mine = this.seq;
		void this.deps.client.me().then(
			(me) => {
				if (mine === this.seq) this.me = me;
			},
			() => {} // the service says it again when the post is sent
		);
	}

	/** Joined: on with the post that was waiting. */
	joined(): void {
		if (this.step.at === 'join') this.ready(this.step.draft);
	}

	/** Closes the dialog; not while a post is on its way. */
	close(): void {
		if (this.posting) return;
		this.seq++;
		this.step = { at: 'closed' };
	}

	/** Posts under `name`. */
	async send(name: string): Promise<void> {
		const step = this.step;
		if (step.at !== 'ready' || this.posting) return;
		const poster = cut(name.trim(), MAX_NAME).trim();
		this.error = null;
		this.seeMyPosts = false;
		if (!poster) {
			this.error = 'Add the name to show on your post.';
			return;
		}
		this.posting = true;
		const { draft } = step;
		const what = JSON.stringify(draft);
		try {
			this.deps.setName(poster);
			let id = await this.wentUp(draft, what);
			if (!id) {
				const at = (this.deps.now ?? Date.now)();
				try {
					id = await this.deps.client.create(newPost(draft, poster));
				} catch (e) {
					if (!(e instanceof CommunityProblem && e.code === 'unavailable')) throw e;
					if (!this.unsure.has(what)) this.unsure.set(what, at);
					id = await this.wentUp(draft, what).catch(() => null);
					if (!id) throw e;
				}
			}
			this.unsure.delete(what);
			this.posting = false;
			const from = this.from;
			this.close();
			this.deps.posted(id, from);
		} catch (e) {
			this.error = communityMessage(e);
			this.seeMyPosts = e instanceof CommunityProblem && e.code === 'live_limit';
			// The limits line was read before: it says what the refusal says.
			if (e instanceof CommunityProblem && (e.code === 'live_limit' || e.code === 'daily_limit' || e.code === 'blocked')) this.readLimits();
		} finally {
			this.posting = false;
		}
	}

	/** The id of a post whose answer never came, when it did go up. Rejects when that can't be told: then it must not be sent again. */
	private async wentUp(draft: Draft, what: string): Promise<string | null> {
		const sentAt = this.unsure.get(what);
		if (sentAt === undefined) return null;
		return postedAlready(draft, await this.deps.client.mine(), sentAt)?.id ?? null;
	}
}
