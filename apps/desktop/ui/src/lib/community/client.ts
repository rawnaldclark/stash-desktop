/**
 * The window's side of Community's calls: the core's `/api/community/*` (stashd passes them to the share service and its answers back
 * as they are; the core adds its own: 401 `bad_key`, 502 `unreachable` / `bad_answer`, 503 `off` / `offline`). Answers are checked
 * here (rules.ts). A failure is a `CommunityProblem` whose code the screen turns into one line (`communityMessage`). This computer's
 * Community key goes on every call once one exists; a write with none is refused here, before anything is sent (Join comes first).
 * Modelled on lib/sessions/client.ts; the wording is the app's (core/data/.../CommunityMessages.kt).
 */
import { at } from '../core';
import { community, KEY_HEADER } from './key';
import { cleanMe, cleanPost, cleanSummary, cleanVoteResult, isPostId, type Me, type Post, type PostSummary, type Vote, type VoteResult } from './rules';
import type { WireTrack } from '../share/rules';

export type CommunityCode =
	| 'off'
	| 'offline'
	| 'unavailable'
	| 'rate_limited'
	| 'bad_key'
	| 'bad_request'
	| 'too_large'
	| 'forbidden'
	| 'blocked'
	| 'gone'
	| 'own_post'
	| 'not_yours'
	| 'listen_first'
	| 'daily_limit'
	| 'live_limit'
	| 'network_limit';

/** A vote refused because the service has no listen on record for this key. */
export const LISTEN_FIRST = 'Play it for 30 seconds to vote.';
/** A vote that was not sent because the post's listen couldn't reach the service yet. */
export const VOTE_NOT_NOW = 'Couldn’t vote right now. Try again.';

export class CommunityProblem extends Error {
	constructor(readonly code: CommunityCode) {
		super(code);
		this.name = 'CommunityProblem';
	}
}

/** The one line a refusal shows. */
export function communityMessage(e: unknown): string {
	switch (e instanceof CommunityProblem ? e.code : 'unavailable') {
		case 'daily_limit':
			return 'You’ve posted 3 times today. Try again tomorrow.';
		case 'live_limit':
			return 'You have 20 posts up. Take one down to post again.';
		case 'network_limit':
			return 'Too many posts from your internet connection today. Try again tomorrow.';
		case 'blocked':
			return 'You can’t post or vote in Community.';
		case 'rate_limited':
			return 'Slow down a moment.';
		case 'too_large':
			return 'This playlist is too big to post.';
		case 'bad_request':
			return 'That can’t be posted. Try something else.';
		case 'gone':
			return 'This post is no longer available.';
		case 'own_post':
			return 'You can’t vote on your own post.';
		case 'not_yours':
			return 'That post isn’t yours.';
		case 'listen_first':
			return LISTEN_FIRST;
		case 'off':
			return 'Community is turned off.';
		case 'offline':
			return 'Stash is offline: Community needs the internet.';
		case 'bad_key':
			return 'Community didn’t accept this computer’s key.';
		case 'unavailable':
			return 'Couldn’t reach Community. Try again.';
		default:
			return 'Something went wrong. Try again.';
	}
}

/**
 * A refusal as one of this screen's codes: the core's own (`{ error: { code } }`) or the service's (`{ error: "code" }`, passed through),
 * read the way the app reads the service's codes.
 */
export function problemOf(status: number, body: unknown): CommunityCode {
	const e = body && typeof body === 'object' ? (body as { error?: unknown }).error : undefined;
	const raw = typeof e === 'string' ? e : e && typeof e === 'object' && typeof (e as { code?: unknown }).code === 'string' ? (e as { code: string }).code : null;
	switch (status) {
		case 400:
		case 415:
			return 'bad_request';
		case 413:
			return 'too_large';
		case 401:
			return 'bad_key';
		case 403:
			return raw === 'blocked' || raw === 'own_post' || raw === 'not_yours' || raw === 'listen_first' ? raw : 'forbidden';
		case 404:
			return 'gone';
		case 429:
			return raw === 'daily_limit' || raw === 'live_limit' || raw === 'network_limit' ? raw : 'rate_limited';
		case 503:
			return raw === 'off' ? 'off' : raw === 'offline' ? 'offline' : 'unavailable';
		default:
			return 'unavailable'; // 502 unreachable / bad_answer, and anything else
	}
}

/** What became of a heard mark sent: `sent` (kept, or kept before), `dropped` (the post is gone or refused it: never again), `retry` (offline, busy). */
export type HeardSend = 'sent' | 'dropped' | 'retry';

/** What a post is made of, for `POST /posts` (the core rebuilds it from these fields; the service cleans the songs). */
export type NewPost = {
	kind: 'playlist' | 'mix' | 'song';
	name: string;
	title: string;
	body: { track: WireTrack } | { covers: string[]; tracks: WireTrack[] };
};

export type CommunityClient = ReturnType<typeof createCommunityClient>;

export function createCommunityClient(fetchFn: typeof fetch = (i, o) => fetch(i, o), base = '', keyOf: () => Promise<string | null> = () => community.key()) {
	/** `needKey`: a write, or a read of Your posts: with no key nothing is sent. */
	async function call(path: string, init: { method?: string; body?: unknown; needKey?: boolean } = {}): Promise<Response> {
		const key = await keyOf();
		if (!key && init.needKey) throw new CommunityProblem('bad_key');
		const headers: Record<string, string> = { Accept: 'application/json' };
		if (key) headers[KEY_HEADER] = key;
		if (init.body !== undefined) headers['Content-Type'] = 'application/json';
		let res: Response;
		try {
			res = await fetchFn(base ? `${base}/api/community${path}` : at(`/api/community${path}`), {
				method: init.method ?? 'GET',
				headers,
				body: init.body === undefined ? undefined : JSON.stringify(init.body),
				signal: AbortSignal.timeout(12_000)
			});
		} catch {
			throw new CommunityProblem('unavailable');
		}
		if (res.ok) return res;
		const j = (await res.json().catch(() => null)) as unknown;
		throw new CommunityProblem(problemOf(res.status, j));
	}
	const body = async (res: Response): Promise<Record<string, unknown>> => {
		const j = (await res.json().catch(() => null)) as unknown;
		if (!j || typeof j !== 'object' || Array.isArray(j)) throw new CommunityProblem('unavailable');
		return j as Record<string, unknown>;
	};
	const must = <T>(v: T | null): T => {
		if (!v) throw new CommunityProblem('unavailable');
		return v;
	};
	const posts = (v: unknown): PostSummary[] => (Array.isArray(v) ? v.map(cleanSummary).filter((p): p is PostSummary => !!p) : []);
	const idOf = (id: string): string => {
		if (!isPostId(id)) throw new CommunityProblem('gone');
		return id;
	};

	return {
		/** Is Community on here (the switch, a share service, online)? Answered by the core itself, nothing is sent out. */
		async status(): Promise<{ on: boolean; enabled: boolean; offline: boolean }> {
			const j = await body(await call('/status'));
			return { on: j.on === true, enabled: j.enabled === true, offline: j.offline === true };
		},
		/** The feed: up to 100 live posts (the service's own "hot" order: the screens order them, chart.ts). */
		async feed(): Promise<PostSummary[]> {
			return posts((await body(await call('/feed'))).posts);
		},
		/** Your posts, newest first, with `hidden` and `expiresAt`. */
		async mine(): Promise<PostSummary[]> {
			return posts((await body(await call('/mine', { needKey: true }))).posts);
		},
		/** The posting limits left (the confirm step's line). */
		async me(): Promise<Me> {
			return must(cleanMe(await body(await call('/me', { needKey: true }))));
		},
		/** One post with its songs. */
		async post(id: string): Promise<Post> {
			return must(cleanPost((await body(await call(`/posts/${idOf(id)}`))).post));
		},
		/** Posts one: the new post's id. */
		async create(input: NewPost): Promise<string> {
			const j = await body(await call('/posts', { method: 'POST', body: input, needKey: true }));
			if (!isPostId(j.id)) throw new CommunityProblem('unavailable');
			return j.id;
		},
		/** Takes your own post down. A post already gone counts as done. */
		async takeDown(id: string): Promise<void> {
			try {
				await call(`/posts/${idOf(id)}`, { method: 'DELETE', needKey: true });
			} catch (e) {
				if (!(e instanceof CommunityProblem && e.code === 'gone')) throw e;
			}
		},
		async vote(id: string, value: Vote): Promise<VoteResult> {
			return must(cleanVoteResult(await body(await call(`/posts/${idOf(id)}/vote`, { method: 'PUT', body: { value }, needKey: true }))));
		},
		/** Tells the service this computer played 30 s from the post. Never throws. */
		async heard(id: string): Promise<HeardSend> {
			try {
				await call(`/posts/${idOf(id)}/heard`, { method: 'PUT', needKey: true });
				return 'sent';
			} catch (e) {
				const code = e instanceof CommunityProblem ? e.code : 'unavailable';
				return code === 'gone' || code === 'own_post' || code === 'blocked' || code === 'bad_key' || code === 'bad_request' || code === 'forbidden' ? 'dropped' : 'retry';
			}
		}
	};
}
