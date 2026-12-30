/**
 * The window's one Community state, wired to the real client, the window's store (`LS`), the player and the toast; and the way a post is
 * played from itself. Kept apart from community.svelte.ts so that file (and its tests) needs no app. Nothing here runs until a screen
 * uses it, and nothing is sent before Join.
 */
import { player } from '../app';
import { itemFromWire } from '../share/links';
import { LS, ui } from '../ui/state.svelte';
import type { LibraryItem } from '../identity';
import { createCommunityClient } from './client';
import { CommunityState } from './community.svelte';
import { createHeardStore } from './heard';
import { createListenCounter } from './listen';
import { community as joining } from './key';
import type { Post } from './rules';

export const client = createCommunityClient();

export const communityState = new CommunityState({
	client,
	heard: createHeardStore(LS),
	key: () => joining.key(),
	notify: (text) => ui.toast(text)
});

/** The post last played from itself: its queue entries (as the window names them), and how much of each post has been heard so far. */
class PostPlay {
	id = $state<string | null>(null);
	entries = $state.raw<ReadonlySet<string>>(new Set());
	heardMs = $state<Record<string, number>>({});

	/** The post whose song `qid` is, or null when that entry isn't from a post. */
	of(qid: string | undefined): string | null {
		return qid !== undefined && this.entries.has(qid) ? this.id : null;
	}
}
export const postPlay = new PostPlay();

/** Counts 30 s of a post's songs played from it, then marks the post heard (the vote wakes). */
const listening = createListenCounter({
	state: player.state,
	onHeard: (id) => communityState.markHeard(id),
	onProgress: (id, ms) => (postPlay.heardMs[id] = ms)
});

/** A post's songs as the player takes them. */
export const itemsOf = (post: Post): LibraryItem[] => (post.kind === 'song' ? (post.track ? [post.track] : []) : (post.tracks ?? [])).map((t) => itemFromWire(t));

/**
 * Plays the post's songs from its song `start` (the post's Play, a row on its page, a song card): the library's own copy where it has
 * the song, else found through the add-ons. 30 s of them played from here count the post as heard. Returns how many were queued.
 */
export async function playPost(post: Post, start = 0): Promise<number> {
	const items = itemsOf(post);
	if (!items.length) return 0;
	listening.begin(post.id);
	const qids = await player.playDescribed(items, start, { from: post.title });
	if (qids.length) {
		listening.queued(post.id, qids);
		postPlay.id = post.id;
		postPlay.entries = new Set(qids);
	} else listening.cancel(post.id);
	return qids.length;
}
