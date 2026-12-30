/**
 * Counts how long a Community post's songs play when they were started from the post (its Play, Shuffle or a row on its page), and
 * calls `onHeard` once that reaches HEARD_AFTER_MS: then this computer may vote on it (the app's CommunityListenTracker; ported from
 * the web player's `src/lib/community/listen.ts`).
 *
 * - **From the post:** only the queue entries that Play made count. `queued` names them by the queue ids the core gave back (`q<qid>`,
 *   what the window calls an entry's `qid`), so the same song queued anywhere else never counts. Until `queued`, nothing counts,
 *   whatever was playing or restored before.
 * - **Real playing time,** as the app counts it: the time that passed between two states while the entry played (not paused, not
 *   buffering), never more than the song itself moved in that time (at its speed, with a little slack), so a sleeping computer adds
 *   nothing. A seek or a skip ahead adds nothing either, and 2x takes 30 real seconds too.
 * - Any of the post's songs counts, and it adds up: the same post played again later carries on from where it was. Nothing is kept
 *   across a restart.
 */
import type { Readable } from 'svelte/store';
import type { PlayerState } from '../api';

/** How long a post's songs must play before this computer can vote on it. */
export const HEARD_AFTER_MS = 30_000;
/** A late state may carry a little more than the time between two (the engine's own allowance). */
const SLACK_MS = 250;

type Session = {
	postId: string;
	/** The post's queue entries, once its Play has made them (`queued`). */
	qids: Set<string> | null;
};

/** What the counter reads of the player's state. */
type Snap = Pick<PlayerState, 'current' | 'playing' | 'buffering' | 'positionMs' | 'speed'>;

export type ListenDeps = {
	state: Readable<Snap>;
	onHeard: (postId: string) => void;
	/** How much of a post has played, each time it changes (Front row's line under the votes). Not told once it is heard. */
	onProgress?: (postId: string, playedMs: number) => void;
	/** A monotonic clock in ms (tests). */
	now?: () => number;
};

/** The window's name for a queue entry the core numbered `qid`. */
export const qidName = (qid: number): string => `q${qid}`;

export function createListenCounter(deps: ListenDeps) {
	const now = deps.now ?? (() => performance.now());
	/** Playing time counted so far, per post. */
	const played = new Map<string, number>();
	let session: Session | null = null;
	/** The last counted moment: which entry, where it was and when. */
	let last: { qid: string; pos: number; at: number } | null = null;
	let latest: Snap | null = null;
	let unsub: (() => void) | null = null;

	function onState(s: Snap) {
		latest = s;
		const x = session;
		const cur = s.current;
		if (!x || !cur || !x.qids) return void (last = null);
		if (!x.qids.has(cur.qid) || !s.playing || s.buffering) return void (last = null);
		const t = now();
		if (last && last.qid === cur.qid) {
			const step = s.positionMs - last.pos;
			if (step > 0) {
				const real = Math.min(t - last.at, step / (s.speed > 0 ? s.speed : 1) + SLACK_MS);
				const total = (played.get(x.postId) ?? 0) + Math.max(0, real);
				played.set(x.postId, total);
				if (total >= HEARD_AFTER_MS) {
					session = null;
					last = null;
					played.delete(x.postId);
					deps.onHeard(x.postId);
					return;
				}
				deps.onProgress?.(x.postId, total);
			}
		}
		last = { qid: cur.qid, pos: s.positionMs, at: t };
	}

	return {
		/** The post is about to be played from itself (just before the core is asked): nothing counts until `queued`. */
		begin(postId: string): void {
			unsub ??= deps.state.subscribe(onState);
			session = { postId, qids: null };
			last = null;
		},
		/** The core has made the post's queue: `qids` (as `q<qid>`) are the entries that count. */
		queued(postId: string, qids: readonly string[]): void {
			const x = session;
			if (!x || x.postId !== postId || x.qids) return;
			x.qids = new Set(qids);
			if (latest) onState(latest);
		},
		/** The post's Play failed: it is not being played from the post. */
		cancel(postId: string): void {
			if (session?.postId === postId) {
				session = null;
				last = null;
			}
		},
		/** Stops listening to the player (tests). */
		stop(): void {
			unsub?.();
			unsub = null;
			session = null;
		}
	};
}

export type ListenCounter = ReturnType<typeof createListenCounter>;
