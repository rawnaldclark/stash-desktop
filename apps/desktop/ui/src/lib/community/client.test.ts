import { describe, expect, it } from 'vitest';
import { communityMessage, CommunityProblem, createCommunityClient, LISTEN_FIRST, problemOf, VOTE_NOT_NOW, type CommunityCode } from './client';

const KEY = 'k'.repeat(43);
const summary = (id: string, o: Record<string, unknown> = {}) => ({ id, kind: 'playlist', title: 'T', name: 'Maya', count: 4, createdAt: 1_790_000_000_000, up: 3, down: 1, ...o });

type Call = { url: string; method: string; headers: Record<string, string>; body: unknown };
/** A fetch that answers from `answer` and keeps what was asked. */
function rig(answer: (c: Call) => { status?: number; body?: unknown } | 'throw', key: string | null = KEY) {
	const calls: Call[] = [];
	const fetchFn = (async (url: string, init: RequestInit) => {
		const c: Call = { url: String(url), method: init.method ?? 'GET', headers: init.headers as Record<string, string>, body: init.body ? JSON.parse(String(init.body)) : undefined };
		calls.push(c);
		const a = answer(c);
		if (a === 'throw') throw new TypeError('network');
		const status = a.status ?? 200;
		return new Response(status === 204 ? null : JSON.stringify(a.body ?? {}), { status, headers: { 'Content-Type': 'application/json' } });
	}) as unknown as typeof fetch;
	return { calls, client: createCommunityClient(fetchFn, 'http://core', async () => key) };
}
const fails = async (p: Promise<unknown>): Promise<CommunityCode> => {
	try {
		await p;
	} catch (e) {
		if (e instanceof CommunityProblem) return e.code;
		throw e;
	}
	throw new Error('did not fail');
};

describe('what a refusal means', () => {
	// The service's own answers, passed through by the core as they are, then the core's own.
	const cases: [number, unknown, CommunityCode][] = [
		[400, { error: 'bad_request' }, 'bad_request'],
		[415, { error: { code: 'unsupported', message: 'x' } }, 'bad_request'],
		[413, { error: 'too_large' }, 'too_large'],
		[401, { error: 'bad_key' }, 'bad_key'],
		[403, { error: 'blocked' }, 'blocked'],
		[403, { error: 'own_post' }, 'own_post'],
		[403, { error: 'listen_first' }, 'listen_first'],
		[403, { error: 'not_yours' }, 'not_yours'],
		[403, { error: 'something_new' }, 'forbidden'],
		[404, { error: 'gone' }, 'gone'],
		[429, { error: 'daily_limit' }, 'daily_limit'],
		[429, { error: 'live_limit' }, 'live_limit'],
		[429, { error: 'network_limit' }, 'network_limit'],
		[429, { error: 'rate_limited' }, 'rate_limited'],
		[503, { error: 'off' }, 'off'],
		[503, { error: 'offline' }, 'offline'],
		[503, { error: { code: 'off' } }, 'off'],
		[503, { error: 'other' }, 'unavailable'],
		[502, { error: 'unreachable' }, 'unavailable'],
		[502, { error: 'bad_answer' }, 'unavailable'],
		[500, null, 'unavailable'],
		[418, 'text', 'unavailable']
	];
	it.each(cases)('%i %j is %s', (status, body, code) => {
		expect(problemOf(status, body)).toBe(code);
	});

	it('every code has its own plain sentence, none of them empty or the raw code', () => {
		const codes: CommunityCode[] = ['off', 'offline', 'unavailable', 'rate_limited', 'bad_key', 'bad_request', 'too_large', 'forbidden', 'blocked', 'gone', 'own_post', 'not_yours', 'listen_first', 'daily_limit', 'live_limit', 'network_limit'];
		const lines = codes.map((c) => communityMessage(new CommunityProblem(c)));
		for (const [i, line] of lines.entries()) {
			expect(line.length).toBeGreaterThan(10);
			expect(line).not.toContain('_');
			expect(line).toMatch(/[.:]$/);
		}
		expect(new Set(lines.filter((_, i) => codes[i] !== 'forbidden' && codes[i] !== 'unavailable')).size).toBe(codes.length - 2);
		// The app's wording, for the ones it has.
		expect(communityMessage(new CommunityProblem('daily_limit'))).toBe('You’ve posted 3 times today. Try again tomorrow.');
		expect(communityMessage(new CommunityProblem('live_limit'))).toBe('You have 20 posts up. Take one down to post again.');
		expect(communityMessage(new CommunityProblem('own_post'))).toBe('You can’t vote on your own post.');
		expect(communityMessage(new CommunityProblem('listen_first'))).toBe(LISTEN_FIRST);
		expect(communityMessage(new Error('boom'))).toBe('Couldn’t reach Community. Try again.');
		expect(VOTE_NOT_NOW).toMatch(/vote/);
	});
});

describe('the calls', () => {
	it('reads go to the core’s /api/community with the key when there is one, and without it when there is none', async () => {
		const withKey = rig(() => ({ body: { posts: [summary('AAAAAAAA')] } }));
		expect((await withKey.client.feed()).map((p) => p.id)).toEqual(['AAAAAAAA']);
		expect(withKey.calls[0]).toMatchObject({ url: 'http://core/api/community/feed', method: 'GET' });
		expect(withKey.calls[0]!.headers['X-Stash-Community-Key']).toBe(KEY);
		const without = rig(() => ({ body: { posts: [] } }), null);
		await without.client.feed();
		expect(without.calls[0]!.headers['X-Stash-Community-Key']).toBeUndefined();
	});

	it('a write, or Your posts, with no key sends nothing and says the key is missing', async () => {
		const { client, calls } = rig(() => ({}), null);
		expect(await fails(client.vote('AAAAAAAA', 1))).toBe('bad_key');
		expect(await fails(client.mine())).toBe('bad_key');
		expect(await fails(client.me())).toBe('bad_key');
		expect(await fails(client.create({ kind: 'song', name: 'M', title: 'T', body: { track: { t: 'a', a: 'b' } } }))).toBe('bad_key');
		expect(await fails(client.takeDown('AAAAAAAA'))).toBe('bad_key');
		expect(await client.heard('AAAAAAAA')).toBe('dropped');
		expect(calls).toEqual([]);
	});

	it('the feed drops rows that are not posts, and cuts what is too long', async () => {
		const { client } = rig(() => ({ body: { posts: [summary('AAAAAAAA', { title: 'x'.repeat(300) }), { id: 'bad' }, null, summary('BBBBBBBB', { kind: 'radio' }), summary('CCCCCCCC')] } }));
		const posts = await client.feed();
		expect(posts.map((p) => p.id)).toEqual(['AAAAAAAA', 'CCCCCCCC']);
		expect(posts[0]!.title.length).toBe(100);
	});

	it('an answer that is not an object, or has no posts, is unavailable or empty', async () => {
		expect(await fails(rig(() => ({ body: [1] })).client.feed())).toBe('unavailable');
		expect(await rig(() => ({ body: {} })).client.feed()).toEqual([]);
	});

	it('an opened post comes with its songs; one with none is unavailable', async () => {
		const ok = rig(() => ({ body: { post: summary('AAAAAAAA', { tracks: [{ t: 'a', a: 'b' }] }) } }));
		expect((await ok.client.post('AAAAAAAA')).tracks).toEqual([{ t: 'a', a: 'b' }]);
		expect(ok.calls[0]!.url).toBe('http://core/api/community/posts/AAAAAAAA');
		expect(await fails(rig(() => ({ body: { post: summary('AAAAAAAA', { tracks: [] }) } })).client.post('AAAAAAAA'))).toBe('unavailable');
	});

	it('a post id that is not 8 letters or digits is gone, and nothing is asked', async () => {
		const { client, calls } = rig(() => ({}));
		expect(await fails(client.post('../x'))).toBe('gone');
		expect(await fails(client.vote('short', 1))).toBe('gone');
		expect(calls).toEqual([]);
	});

	it('a vote sends only its value, and answers the new counts', async () => {
		const { client, calls } = rig(() => ({ body: { up: 4, down: 1, myVote: 1 } }));
		expect(await client.vote('AAAAAAAA', 1)).toEqual({ up: 4, down: 1, myVote: 1 });
		expect(calls[0]).toMatchObject({ url: 'http://core/api/community/posts/AAAAAAAA/vote', method: 'PUT', body: { value: 1 } });
		expect(await fails(rig(() => ({ body: { up: 'x' } })).client.vote('AAAAAAAA', 1))).toBe('unavailable');
	});

	it('posting answers the new id, and Me its limits', async () => {
		const made = rig(() => ({ status: 201, body: { id: 'NEWPOST1' } }));
		const input = { kind: 'playlist' as const, name: 'Maya', title: 'T', body: { covers: [], tracks: [{ t: 'a', a: 'b' }] } };
		expect(await made.client.create(input)).toBe('NEWPOST1');
		expect(made.calls[0]).toMatchObject({ url: 'http://core/api/community/posts', method: 'POST', body: input });
		expect(await fails(rig(() => ({ status: 201, body: { id: 'no' } })).client.create(input))).toBe('unavailable');
		expect(await rig(() => ({ body: { postsLeftToday: 2, spotsFree: 17, blocked: false } })).client.me()).toEqual({ postsLeftToday: 2, spotsFree: 17, blocked: false });
	});

	it('each refusal the service or the core can give arrives as its code', async () => {
		for (const [status, body, code] of [[429, { error: 'daily_limit' }, 'daily_limit'], [403, { error: 'listen_first' }, 'listen_first'], [502, { error: 'unreachable' }, 'unavailable'], [503, { error: 'offline' }, 'offline'], [503, { error: 'off' }, 'off'], [401, { error: 'bad_key' }, 'bad_key']] as const) {
			const { client } = rig(() => ({ status, body }));
			expect(await fails(client.vote('AAAAAAAA', 1))).toBe(code);
		}
	});

	it('a network failure is unavailable', async () => {
		expect(await fails(rig(() => 'throw').client.feed())).toBe('unavailable');
	});

	it('taking a post down counts a post already gone as done, and says so for anything else', async () => {
		const gone = rig(() => ({ status: 404, body: { error: 'gone' } }));
		await expect(gone.client.takeDown('AAAAAAAA')).resolves.toBeUndefined();
		expect(gone.calls[0]).toMatchObject({ method: 'DELETE', url: 'http://core/api/community/posts/AAAAAAAA' });
		expect(await fails(rig(() => ({ status: 403, body: { error: 'not_yours' } })).client.takeDown('AAAAAAAA'))).toBe('not_yours');
	});

	it('a heard mark is sent, dropped for good when refused, and kept waiting when it could not go', async () => {
		const sent = rig(() => ({ status: 204 }));
		expect(await sent.client.heard('AAAAAAAA')).toBe('sent');
		expect(sent.calls[0]).toMatchObject({ method: 'PUT', url: 'http://core/api/community/posts/AAAAAAAA/heard', body: undefined });
		expect(await rig(() => ({ status: 404, body: { error: 'gone' } })).client.heard('AAAAAAAA')).toBe('dropped');
		expect(await rig(() => ({ status: 403, body: { error: 'own_post' } })).client.heard('AAAAAAAA')).toBe('dropped');
		for (const a of [{ status: 503, body: { error: 'offline' } }, { status: 503, body: { error: 'off' } }, { status: 429, body: { error: 'rate_limited' } }, { status: 502, body: { error: 'unreachable' } }]) {
			expect(await rig(() => a).client.heard('AAAAAAAA')).toBe('retry');
		}
		expect(await rig(() => 'throw').client.heard('AAAAAAAA')).toBe('retry');
	});
});
