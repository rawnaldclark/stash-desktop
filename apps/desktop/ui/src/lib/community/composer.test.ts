import { describe, expect, it } from 'vitest';
import { createCommunityClient } from './client';
import { PostComposer, type ComposerDeps, type From } from './composer.svelte';
import { songDraft, type Drafted } from './post-draft';

const KEY = 'k'.repeat(43);
const NOW = 1_790_000_000_000;
const DRAFT = songDraft({ t: 'Alpha', a: 'Someone' });
const row = (o: object = {}) => ({ id: 'OLD00001', kind: 'song', title: 'Alpha', artist: 'Someone', name: 'Maya', count: 1, createdAt: NOW + 1000, up: 0, down: 0, ...o });
const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status });

type Reply = () => Response | Promise<Response>;
/** A composer on the real client over a fake fetch (nothing leaves the test). */
function rig(o: { key?: string | null; name?: string; draft?: () => Promise<Drafted> } = {}) {
	const sent: { method: string; path: string; body?: unknown }[] = [];
	const answers: Record<string, Reply> = {
		me: () => json(200, { postsLeftToday: 2, spotsFree: 19, blocked: false }),
		mine: () => json(200, { posts: [] }),
		posts: () => json(201, { id: 'NEW00001' })
	};
	const key = { now: o.key === undefined ? KEY : o.key };
	const name = { now: o.name ?? 'Maya' };
	const posted: [string, From][] = [];
	const fake = (async (url: string, init: RequestInit) => {
		const path = url.split('/').at(-1)!;
		sent.push({ method: init.method!, path, ...(init.body ? { body: JSON.parse(String(init.body)) } : {}) });
		return answers[path]!();
	}) as typeof fetch;
	const deps: ComposerDeps<string> = {
		client: createCommunityClient(fake, 'http://core.test', async () => key.now),
		key: async () => key.now,
		draft: o.draft ?? (async () => DRAFT),
		name: () => name.now,
		setName: (n) => void (name.now = n),
		posted: (id, from) => void posted.push([id, from]),
		now: () => NOW
	};
	return { c: new PostComposer(deps), sent, answers, key, name, posted, creates: () => sent.filter((s) => s.method === 'POST').length };
}
const settle = () => new Promise((r) => setTimeout(r, 5));

describe('posting to Community', () => {
	it('opens on what goes up and the limits left, and posts it under the kept name', async () => {
		const r = rig();
		await r.c.post('song');
		await settle();
		expect(r.c.step).toMatchObject({ at: 'ready' });
		expect(r.c.me).toEqual({ postsLeftToday: 2, spotsFree: 19, blocked: false });
		expect(r.creates()).toBe(0);
		await r.c.send(r.c.name);
		expect(r.sent.at(-1)).toEqual({ method: 'POST', path: 'posts', body: { kind: 'song', name: 'Maya', title: 'Alpha', body: { track: { t: 'Alpha', a: 'Someone' } } } });
		expect(r.posted).toEqual([['NEW00001', 'menu']]);
		expect(r.c.open).toBe(false);
	});

	it('asks to join first, sends nothing before, then goes on with the same post', async () => {
		const r = rig({ key: null });
		await r.c.post('song', 'pick');
		await settle();
		expect(r.c.step.at).toBe('join');
		await r.c.send('Maya');
		expect(r.sent).toEqual([]);
		r.key.now = KEY;
		r.c.joined();
		expect(r.c.step).toMatchObject({ at: 'ready', draft: { title: 'Alpha' } });
		await r.c.send('Maya');
		expect(r.posted).toEqual([['NEW00001', 'pick']]);
	});

	it('wants a name, cuts it to 40 characters and keeps it', async () => {
		const r = rig({ name: '' });
		await r.c.post('song');
		await r.c.send('   ');
		expect(r.c.error).toBe('Add the name to show on your post.');
		expect(r.creates()).toBe(0);
		await r.c.send(` ${'n'.repeat(50)} `);
		expect(r.name.now).toBe('n'.repeat(40));
		expect(r.posted).toHaveLength(1);
	});

	it('sends a double click once, and stays open while it is out', async () => {
		const r = rig();
		let answer!: (v: Response) => void;
		r.answers.posts = () => new Promise((ok) => (answer = ok));
		await r.c.post('song');
		const first = r.c.send('Maya');
		const second = r.c.send('Maya');
		await settle();
		r.c.close();
		r.c.pick();
		void r.c.post('other');
		expect(r.c.step.at).toBe('ready');
		expect(r.c.posting).toBe(true);
		answer(json(201, { id: 'NEW00001' }));
		await Promise.all([first, second]);
		await r.c.send('Maya');
		expect(r.creates()).toBe(1);
		expect(r.posted).toHaveLength(1);
	});

	it.each([
		[429, 'daily_limit', 'You’ve posted 3 times today. Try again tomorrow.', false],
		[429, 'live_limit', 'You have 20 posts up. Take one down to post again.', true],
		[429, 'network_limit', 'Too many posts from your internet connection today. Try again tomorrow.', false],
		[429, 'rate_limited', 'Slow down a moment.', false],
		[413, 'too_large', 'This playlist is too big to post.', false],
		[400, 'bad_request', 'That can’t be posted. Try something else.', false],
		[403, 'blocked', 'You can’t post or vote in Community.', false],
		[503, 'offline', 'Stash is offline: Community needs the internet.', false],
		[503, 'off', 'Community is turned off.', false]
	])('a refusal stays on the dialog with its reason (%i %s)', async (status, code, says, offers) => {
		const r = rig();
		r.answers.posts = () => json(status, { error: code });
		await r.c.post('song');
		await r.c.send('Maya');
		expect(r.c.error).toBe(says);
		expect(r.c.seeMyPosts).toBe(offers);
		expect(r.c.step.at).toBe('ready');
		expect(r.c.posting).toBe(false);
		// The limits are read again only when the refusal says they changed.
		expect(r.sent.filter((s) => s.path === 'me')).toHaveLength(['daily_limit', 'live_limit', 'blocked'].includes(code) ? 2 : 1);
		// The service answered: it did not go up, so trying again sends it.
		r.answers.posts = () => json(201, { id: 'NEW00001' });
		await r.c.send('Maya');
		expect(r.creates()).toBe(2);
		expect(r.posted).toHaveLength(1);
	});

	it('a post whose answer was lost but that went up counts as posted', async () => {
		const r = rig();
		r.answers.posts = () => Promise.reject(new Error('timed out'));
		r.answers.mine = () => json(200, { posts: [row()] });
		await r.c.post('song');
		await r.c.send('Maya');
		expect(r.posted).toEqual([['OLD00001', 'menu']]);
		expect(r.creates()).toBe(1);
	});

	it('a lost answer is looked into before the same thing is sent again, also after the dialog was closed', async () => {
		const r = rig();
		r.answers.posts = () => json(502, { error: { code: 'unreachable' } });
		r.answers.mine = () => json(502, { error: { code: 'unreachable' } });
		await r.c.post('song');
		await r.c.send('Maya');
		expect(r.c.error).toBe('Couldn’t reach Community. Try again.');
		// Still not known: it isn't sent.
		await r.c.send('Maya');
		expect(r.creates()).toBe(1);
		r.c.close();
		await r.c.post('song');
		r.answers.mine = () => json(200, { posts: [row()] });
		await r.c.send('Maya');
		expect(r.creates()).toBe(1);
		expect(r.posted).toEqual([['OLD00001', 'menu']]);
	});

	it('a lost answer for something that did not go up can be sent again', async () => {
		const r = rig();
		r.answers.posts = () => Promise.reject(new Error('timed out'));
		await r.c.post('song');
		await r.c.send('Maya');
		expect(r.c.error).toBe('Couldn’t reach Community. Try again.');
		r.answers.posts = () => json(201, { id: 'NEW00001' });
		await r.c.send('Maya');
		expect(r.creates()).toBe(2);
		expect(r.posted).toEqual([['NEW00001', 'menu']]);
	});

	it('what can’t be posted says why, and what can’t be read says so', async () => {
		const r = rig({ draft: async () => ({ problem: 'This playlist is empty.' }) });
		await r.c.post('list');
		expect(r.c.step).toEqual({ at: 'problem', message: 'This playlist is empty.' });
		const broken = rig({ draft: () => Promise.reject(new Error('the core')) });
		await broken.c.post('list');
		expect(broken.c.step).toEqual({ at: 'problem', message: 'Something went wrong. Try again.' });
	});

	it('a dialog closed while it was getting ready stays closed', async () => {
		const r = rig();
		const run = r.c.post('song');
		r.c.close();
		await run;
		expect(r.c.step.at).toBe('closed');
	});
});
