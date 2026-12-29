import { afterEach, describe, expect, it, vi } from 'vitest';
import * as acct from './account-client';

type Sent = { url: string; method: string; body: unknown };

/** The core, as far as these calls see it: every request is kept, and answered with `reply` (status, JSON). */
function core(reply: (s: Sent) => [number, unknown]) {
	const sent: Sent[] = [];
	vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
		const s = { url, method: init?.method ?? 'GET', body: init?.body ? JSON.parse(String(init.body)) : undefined };
		sent.push(s);
		const [status, json] = reply(s);
		return new Response(JSON.stringify(json), { status, headers: { 'Content-Type': 'application/json' } });
	});
	return sent;
}

afterEach(() => vi.unstubAllGlobals());

describe('the account client', () => {
	it('calls the core’s routes with the web service’s method names', async () => {
		const sent = core((s) => [200, s.url.endsWith('/recovery/new') ? { available: true, code: 'ABCD-EFGH-IJKL-MNOP-QRST-UVWX' } : s.url.endsWith('/recovery/file') ? { saved: true } : s.url.endsWith('/everywhere') ? { hadCode: true } : { available: true }]);
		await acct.view();
		await acct.create({ name: 'listener_one', password: 'tulip lantern 42', share: false });
		expect(await acct.makeRecoveryCode()).toBe('ABCD-EFGH-IJKL-MNOP-QRST-UVWX');
		await acct.saveRecovery();
		expect(await acct.saveCodeFile()).toBe(true);
		await acct.signIn({ name: 'listener_one', code: 'ABCDEFGHIJKLMNOPQRSTUVWX' });
		await acct.setPassword('violet harbour 77');
		await acct.setRecord(true);
		expect((await acct.signOutEverywhere('violet harbour 77')).hadCode).toBe(true);
		await acct.deleteAccount('violet harbour 77');
		await acct.signOut();
		await acct.refresh();
		await acct.dismissPasswordChanged();
		expect(sent.map((s) => `${s.method} ${s.url}`)).toEqual([
			'GET /api/account',
			'POST /api/account/create',
			'POST /api/account/recovery/new',
			'POST /api/account/recovery/save',
			'POST /api/account/recovery/file',
			'POST /api/account/signin',
			'POST /api/account/password',
			'POST /api/account/record',
			'POST /api/account/everywhere',
			'POST /api/account/delete',
			'POST /api/account/signout',
			'POST /api/account/refresh',
			'POST /api/account/password-changed/seen'
		]);
		expect(sent[1]!.body).toEqual({ name: 'listener_one', password: 'tulip lantern 42', share: false });
		expect(sent[5]!.body).toEqual({ name: 'listener_one', code: 'ABCDEFGHIJKLMNOPQRSTUVWX' });
		// The code on screen is the core's to register: the window never sends it back.
		expect(sent[3]!.body).toEqual({});
		expect(sent[7]!.body).toEqual({ on: true });
	});

	it('reads a refusal’s code, how long to wait, and a taken name that may be the listener’s own', async () => {
		core((s) =>
			s.url.endsWith('/create')
				? [400, { code: 'taken', message: 'That name is taken. If you just made this account, sign in with it.', maybeMine: true, error: { code: 'taken', message: 'x' } }]
				: [400, { code: 'wait', message: 'Too many tries. Try again in 2 minutes.', retryAfter: 120 }]
		);
		const taken = await acct.create({ name: 'listener_one', password: 'x', share: true }).catch((e) => e);
		expect(taken).toBeInstanceOf(acct.AccountError);
		expect([taken.code, taken.maybeMine, taken.message]).toEqual(['taken', true, 'That name is taken. If you just made this account, sign in with it.']);
		const wait = await acct.signIn({ name: 'listener_one', password: 'x' }).catch((e) => e);
		expect([wait.code, wait.retryAfter, wait.maybeMine]).toEqual(['wait', 120, false]);
	});

	it('says the core is not answering when it isn’t', async () => {
		vi.stubGlobal('fetch', async () => {
			throw new TypeError('Failed to fetch');
		});
		const e = await acct.view().catch((x) => x);
		expect([e.code, e.message]).toEqual(['core', 'The Stash core is not answering.']);
		// Leaving the sign-up never throws, answered or not.
		expect(() => acct.discardDraft()).not.toThrow();
	});

	it('asks the mirror: a run, the front, the likes answer bound to its counts, the held unlikes, a playlist’s removal', async () => {
		const sent = core((s) => [200, s.url.includes('/removal/') ? { how: 'notYet', message: 'x' } : s.url.endsWith('/reach') ? { reached: false } : { on: true, question: null, heldRemovals: 0 }]);
		const q = { kind: 'likes' as const, oneWay: false, here: 30, there: 40, both: 6, combined: 64, since: 812, changedSinceAnswer: false };
		await acct.mirror();
		await acct.sync();
		await acct.front();
		await acct.answer('combine', q);
		await acct.release(false);
		expect(await acct.removal('17')).toEqual({ how: 'notYet', message: 'x' });
		expect(await acct.reached()).toBe(false);
		await acct.rename('Stash on the desk');
		await acct.removeDevice('d_phone');
		await acct.dismissNotice();
		expect(sent.map((s) => `${s.method} ${s.url}`)).toEqual([
			'GET /api/mirror',
			'POST /api/mirror/sync',
			'POST /api/mirror/sync',
			'POST /api/mirror/answer',
			'POST /api/mirror/release',
			'GET /api/mirror/removal/17',
			'GET /api/mirror/reach',
			'POST /api/link/rename',
			'POST /api/link/remove',
			'POST /api/link/notice/seen'
		]);
		expect(sent[1]!.body).toEqual({});
		expect(sent[2]!.body).toEqual({ front: true });
		expect(sent[3]!.body).toEqual({ choice: 'combine', since: 812, here: 30, there: 40, both: 6 });
		expect(sent[4]!.body).toEqual({ send: false });
		expect(sent[7]!.body).toEqual({ name: 'Stash on the desk' });
		expect(sent[8]!.body).toEqual({ id: 'd_phone' });
	});
});
