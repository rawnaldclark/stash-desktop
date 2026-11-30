#!/usr/bin/env node
// Accounts plan A4 step 9, by hand and scripted: every account flow through the desktop window's own screens (headless
// Chromium driving the window a test core serves), two test cores on scratch libraries ("Desk PC" and "Studio Laptop"), the
// LOCAL sync Worker only (wrangler dev on 127.0.0.1:8796 with a fresh --persist-to: it allows 10 new accounts a day).
// PASS/FAIL per step; nothing secret is printed. ENV is the folder scripts/accounts-window-fixtures.mjs fills.
//   WEB=<checkout with @playwright/test> STASHD=<stashd.exe> ENV=<fixtures folder> UI=<apps/desktop/ui/dist>
//   CHROMIUM=<a Playwright Chromium's executable> [SHOTS=<dir for failure captures>] [TRACE_PLAYLISTS=1]
//   node scripts/accounts-window.e2e.mjs
import { spawn } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, rmSync } from 'node:fs';
import { createRequire } from 'node:module';
import { createServer } from 'node:net';
import { join } from 'node:path';

const { WEB, STASHD, ENV, UI, CHROMIUM } = process.env;
const SHOTS = process.env.SHOTS ?? '';
const SYNC = 'http://127.0.0.1:8796';
const { chromium } = createRequire(join(WEB, 'package.json'))('@playwright/test');

const PW = 'violet tram seven kettle';
const PW2 = 'harbour lantern ninety two';
const PW3 = 'copper kettle under moon';
const PW4 = 'seven quiet lanterns glow';
const NAME = `flow_${Math.random().toString(36).slice(2, 8)}`;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const J = (v) => JSON.stringify(v);
const check = (ok, m) => {
	if (!ok) throw new Error(m);
};

let failures = 0;
let n = 0;
let page = null;
async function step(what, fn) {
	n++;
	try {
		const note = await fn();
		console.log(`PASS ${String(n).padStart(2)}. ${what}${note ? `  (${note})` : ''}`);
		if (process.env.TRACE_PLAYLISTS && globalThis.tracePl) console.log(`      playlists ${await globalThis.tracePl()}`);
	} catch (e) {
		failures++;
		console.log(`FAIL ${String(n).padStart(2)}. ${what}\n       ${String(e?.message ?? e).split('\n').slice(0, 6).join('\n       ')}`);
		if (SHOTS && page) await page.screenshot({ path: join(SHOTS, `flow-fail-${n}.png`) }).catch(() => {});
	}
}
async function until(what, fn, ms = 45_000) {
	const end = Date.now() + ms;
	let last;
	while (Date.now() < end) {
		last = await fn();
		if (last === true) return;
		await sleep(1000);
	}
	throw new Error(`never: ${what}${last !== undefined && last !== true ? ` (last: ${J(last)})` : ''}`);
}

// ------------------------------------------------------------------------------------------------ test cores

const freePort = () =>
	new Promise((res, rej) => {
		const s = createServer();
		s.once('error', rej);
		s.listen(0, '127.0.0.1', () => {
			const { port } = s.address();
			s.close(() => res(port));
		});
	});
const children = [];
async function startCore(tag, lib, computer) {
	const dir = join(ENV, 'runs', tag);
	rmSync(dir, { recursive: true, force: true });
	mkdirSync(dir, { recursive: true });
	for (const f of ['library.db', 'library.db-wal', 'library.db-shm']) if (existsSync(join(ENV, lib, f))) copyFileSync(join(ENV, lib, f), join(dir, f));
	const port = await freePort();
	const env = { ...process.env, STASH_ACCOUNTS: '1', STASH_NO_PHONE: '1', STASH_SYNC_URL: SYNC, COMPUTERNAME: computer };
	delete env.STASH_PHONE_FOLDER;
	const child = spawn(STASHD, ['serve', '--db', join(dir, 'library.db'), '--port', String(port), '--ui', UI, '--no-audio', '--no-youtube', '--recovery-file-to', join(dir, 'recovery.txt')], {
		env,
		stdio: ['ignore', 'ignore', 'ignore']
	});
	children.push(child);
	const base = `http://127.0.0.1:${port}`;
	for (let i = 0; i < 150; i++) {
		try {
			const r = await fetch(`${base}/api/account`);
			if (r.ok && (await r.json()).available === true) return { base };
		} catch {
			/* not up yet */
		}
		await sleep(200);
	}
	throw new Error('a test core never answered');
}
async function api(c, method, path, body) {
	const r = await fetch(c.base + path, { method, headers: body ? { 'content-type': 'application/json' } : {}, body: body ? J(body) : undefined });
	const text = await r.text();
	if (!r.ok) throw new Error(`${method} ${path}: HTTP ${r.status} ${text.slice(0, 200)}`);
	return text ? JSON.parse(text) : null;
}
const liked = async (c) => (await api(c, 'GET', '/api/liked?offset=0&limit=1000')).rows;
const playlists = async (c) => (await api(c, 'GET', '/api/playlists')).rows;
const sync = (c) => api(c, 'POST', '/api/mirror/sync', {}).catch(() => null);
const both = async (A, B) => {
	await sync(A);
	await sync(B);
	await sync(A);
};
const account = (c) => api(c, 'GET', '/api/account');

// ------------------------------------------------------------------------------------------------ the windows

const dialog = (p) => p.locator('dialog.af');
const cta = (p) => dialog(p).locator('.af-cta:not(.glass):visible').first();
const toast = (p, text) => p.locator('.toast', { hasText: text }).first().waitFor({ timeout: 20000 });
async function yourStash(p, c) {
	await p.goto(`${c.base}/settings?c=stash`, { waitUntil: 'load' });
	await p.locator('header.head').waitFor();
	await p.locator('.st .me-card, .st .join').first().waitFor({ timeout: 20000 });
	await sleep(600);
}
async function signInWindow(p, c, name, how) {
	await yourStash(p, c);
	await p.locator('.join').getByRole('button', { name: 'I have an account' }).click();
	await dialog(p).locator('#af-in-name').fill(name);
	if (how.code) {
		await dialog(p).getByRole('button', { name: /Forgot it/ }).click();
		await dialog(p).locator('#af-in-code').fill(how.code);
	} else await dialog(p).locator('#af-in-pw').fill(how.password);
	await cta(p).click();
}

const A = await startCore('flows-a', 'pc-a', 'Desk PC');
const B = await startCore('flows-b', 'pc-b', 'Studio Laptop');
const browser = await chromium.launch({ headless: true, ...(CHROMIUM ? { executablePath: CHROMIUM } : {}) });
const errors = [];
const open = async (c) => {
	const p = await (await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: 'dark', reducedMotion: 'reduce' })).newPage();
	p.on('pageerror', (e) => errors.push(e.message));
	await p.goto(c.base + '/', { waitUntil: 'load' });
	await p.locator('.ap').waitFor({ timeout: 20000 });
	return p;
};
let code = '';
let pa, pb;
try {
	// seed: A likes 13 songs and has a playlist; B likes 4 of its own and has 3 plays
	const ta = (await api(A, 'GET', '/api/tracks?offset=0&limit=200')).rows;
	for (const t of ta.slice(0, 13)) await api(A, 'POST', '/api/tracks/like', { id: t.id, liked: true });
	const made = await api(A, 'POST', '/api/playlists', { name: 'Late Night' });
	const plA = made.id ?? made.playlists.find((x) => x.name === 'Late Night').id;
	await api(A, 'POST', `/api/playlists/${plA}/add`, { ids: ta.slice(2, 9).map((t) => t.id) });
	const tb = (await api(B, 'GET', '/api/tracks?offset=0&limit=200')).rows;
	for (const t of tb.slice(0, 4)) await api(B, 'POST', '/api/tracks/like', { id: t.id, liked: true });
	pa = await open(A);
	pb = await open(B);
	globalThis.tracePl = async () => `A ${J((await playlists(A)).map((x) => `${x.id}:${x.name}`))} B ${J((await playlists(B)).map((x) => `${x.id}:${x.name}`))}`;

	await step('[Desk PC] create: name, password, listening, recovery code (saved), "You\'re in"', async () => {
		page = pa;
		await pa.locator('.ap').click();
		await dialog(pa).getByRole('button', { name: 'Create your Stash' }).click();
		await dialog(pa).locator('#af-name').fill(NAME);
		await cta(pa).click();
		await dialog(pa).locator('#af-pw').fill(PW);
		await cta(pa).click();
		await dialog(pa).locator('.af-opt.first').click();
		await cta(pa).click();
		await dialog(pa).locator('.af-grid').waitFor({ timeout: 30000 });
		code = (await dialog(pa).locator('.af-grid span').allTextContents()).join('');
		check(code.length === 24, 'a 24-character code');
		await cta(pa).click();
		await dialog(pa).getByRole('heading', { name: /You.re in/ }).waitFor({ timeout: 30000 });
		await cta(pa).click();
		await pa.locator('.ap.in').waitFor();
		const v = await account(A);
		check(v.signedIn && v.name === NAME && v.recovery === true && v.record?.on === true, J({ signedIn: v.signedIn, recovery: v.recovery, record: v.record }));
	});

	await step('[Desk PC] sign out of this computer: signed out, its library stays', async () => {
		const before = (await liked(A)).length;
		await yourStash(pa, A);
		await pa.locator('.me-pill').click();
		await pa.locator('[aria-labelledby="st-out-q"] button', { hasText: /^Sign out$/ }).click();
		await toast(pa, 'Signed out of this computer');
		await pa.locator('.join').waitFor();
		check(!(await account(A)).signedIn, 'still signed in');
		const after = (await liked(A)).length;
		check(after === before, `likes ${before} -> ${after}`);
		return `${after} likes kept`;
	});

	await step('[Desk PC] sign in by password: "Welcome back", no likes question (same likes)', async () => {
		await signInWindow(pa, A, NAME, { password: PW });
		await dialog(pa).getByRole('heading', { name: /Welcome back,/ }).waitFor({ timeout: 45000 });
		await cta(pa).click();
		check((await account(A)).signedIn, 'not signed in');
	});

	await step('[core] signing out and back in keeps one copy of each playlist (same songs = one, sync-v1 §7.4)', async () => {
		// The mirror forgets its ids at sign-out; at the first merge after it, the playlist here holds the account's songs, so it
		// becomes the account's again instead of staying beside it as "Late Night (computer)".
		await sync(A);
		const names = (await playlists(A)).map((x) => x.name);
		check(names.length === 1 && names[0] === 'Late Night', `Desk PC now has ${J(names)}`);
	});

	await step('[Studio Laptop] sign in by recovery code: a new password first, then the likes question, combined', async () => {
		page = pb;
		await signInWindow(pb, B, NAME, { code: code.toLowerCase() });
		await dialog(pb).locator('#af-new-pw').waitFor({ timeout: 45000 });
		check((await account(B)).mustSetPassword === true, 'mustSetPassword');
		await dialog(pb).locator('#af-new-pw').fill(PW2);
		await cta(pb).click();
		await dialog(pb).getByRole('heading', { name: 'This computer has likes too' }).waitFor({ timeout: 45000 });
		await dialog(pb).locator('.af-opt.first').click(); // combine
		await cta(pb).click();
		await dialog(pb).getByRole('heading', { name: /Welcome back/ }).waitFor({ timeout: 45000 });
		await cta(pb).click();
		check((await account(B)).mustSetPassword !== true, 'still must set a password');
		await both(A, B);
		await until('17 likes on both', async () => {
			await both(A, B);
			const [a, b] = [(await liked(A)).length, (await liked(B)).length];
			return a === 17 && b === 17 ? true : { a, b };
		});
		return '13 + 4 = 17 likes on both';
	});

	await step('[Desk PC] "Password changed on another device": said once, OK dismisses it', async () => {
		page = pa;
		await yourStash(pa, A);
		const card = pa.locator('.set-na', { hasText: 'Password changed on another device' });
		await card.waitFor({ timeout: 20000 });
		await card.getByRole('button', { name: 'OK' }).click();
		await card.waitFor({ state: 'detached' });
		check((await account(A)).passwordChanged !== true, 'still passwordChanged');
	});

	await step('[Desk PC] coming to the front asks the mirror for a run (POST /api/mirror/sync {front:true})', async () => {
		const seen = new Promise((res) => {
			pa.on('request', (r) => {
				if (r.url().endsWith('/api/mirror/sync') && r.method() === 'POST' && (r.postData() ?? '').includes('"front":true')) res(true);
			});
		});
		await pa.evaluate(() => window.dispatchEvent(new Event('focus')));
		check(await Promise.race([seen, sleep(8000).then(() => false)]), 'no front run asked');
	});

	await step('[Desk PC] change password: other devices stay signed in', async () => {
		await yourStash(pa, A);
		await pa.locator('.set-ctl button', { hasText: 'Change' }).click();
		await pa.locator('#st-new-pw').fill(PW3);
		await pa.getByRole('button', { name: 'Save password' }).click();
		await toast(pa, 'Password changed.');
		await api(B, 'POST', '/api/account/refresh', {}).catch(() => {});
		check((await account(B)).signedIn, 'Studio Laptop was signed out');
	});

	await step('[Desk PC] a new recovery code: shown, registered on "I\'ve saved it"', async () => {
		await pa.locator('.set-ctl button', { hasText: 'New code' }).click();
		await pa.locator('.st-code').waitFor();
		const fresh = (await pa.locator('.st-code span').allTextContents()).join('');
		check(fresh.length === 24 && fresh !== code, 'a new 24-character code');
		await pa.getByRole('button', { name: "I've saved it" }).click();
		await toast(pa, 'The old one no longer works');
		code = fresh;
		check((await account(A)).recovery === true, 'no recovery code');
	});

	await step('[Desk PC] rename this computer: the other computer sees the new name', async () => {
		await pa.locator('.dev-list .set-row', { hasText: 'This computer' }).getByRole('button', { name: 'Rename' }).click();
		await pa.locator('#st-dev-name').fill('Desk PC upstairs');
		await pa.locator('.dev-rename').getByRole('button', { name: 'Save' }).click();
		await pa.locator('.dev-list .set-name', { hasText: 'Desk PC upstairs' }).waitFor({ timeout: 15000 });
		await until('Studio Laptop sees the name', async () => {
			const v = await api(B, 'POST', '/api/link/refresh', {});
			return v.devices.some((d) => d.name === 'Desk PC upstairs') ? true : v.devices.map((d) => d.name);
		});
	});

	await step('[History] a play on Studio Laptop shows on Desk PC as "on Studio Laptop"', async () => {
		const now = Date.now();
		const d = (t) => ({ title: t.title, artist: t.artist, album: t.album ?? undefined, durationMs: t.duration_ms });
		await api(B, 'POST', '/api/import', { kind: 'stash-web-library', v: 1, likes: [], playlists: [], history: [{ item: d(ta[4]), playedAt: now - 60_000 }, { item: d(tb[1]), playedAt: now - 120_000 }] });
		let said = '';
		await until('the plays on Desk PC', async () => {
			await both(A, B);
			await pa.goto(`${A.base}/library?tab=history`, { waitUntil: 'load' });
			await sleep(1200);
			const on = await pa.locator('.tr-on').allTextContents();
			said = on[0] ?? '';
			return on.length >= 2 && on.every((t) => t === 'on Studio Laptop') ? true : on;
		});
		return said;
	});

	await step('[Desk PC] playlist delete in the account\'s space: "every device", gone on both', async () => {
		const target = (await playlists(A)).find((x) => x.name === 'Late Night');
		check(target, 'no "Late Night" on Desk PC');
		await pa.goto(`${A.base}/playlist/${target.id}`, { waitUntil: 'load' });
		await pa.locator('button[aria-label="Delete playlist"]').click();
		await pa.locator('.del-where', { hasText: 'every device signed in to your Stash' }).waitFor({ timeout: 15000 });
		check((await playlists(B)).some((x) => x.name === 'Late Night'), 'Studio Laptop never had it');
		await pa.getByRole('button', { name: 'Delete this playlist' }).click();
		await until('gone on Desk PC', async () => !(await playlists(A)).some((x) => x.id === target.id));
		await until('gone on Studio Laptop', async () => {
			await both(A, B);
			return !(await playlists(B)).some((x) => x.name === 'Late Night');
		});
		return `left: Desk PC ${J((await playlists(A)).map((x) => x.name))}, Studio Laptop ${J((await playlists(B)).map((x) => x.name))}`;
	});

	await step('[Desk PC] a playlist delete while still catching up: said, and nothing is deleted (removal answered notYet)', async () => {
		await api(A, 'POST', '/api/playlists', { name: 'Kept list' });
		const kept = (await playlists(A)).find((x) => x.name === 'Kept list');
		await pa.route('**/api/mirror/removal/**', (route) => route.fulfill({ json: { how: 'notYet', message: 'Your Stash is still catching up on this computer. Try again in a moment.' } }));
		await pa.goto(`${A.base}/playlist/${kept.id}`, { waitUntil: 'load' });
		await pa.locator('button[aria-label="Delete playlist"]').click();
		await pa.locator('.del-where', { hasText: 'still catching up' }).waitFor({ timeout: 15000 });
		check(await pa.getByRole('button', { name: 'Delete this playlist' }).isDisabled(), 'the delete is not held back');
		await pa.unroute('**/api/mirror/removal/**');
		check((await playlists(A)).some((x) => x.name === 'Kept list'), 'it was deleted');
	});

	let heldN = 0;
	await step('[Desk PC] held unlikes: 60 of 77 unliked at once are held; "Keep the likes" keeps them', async () => {
		const T = Date.now();
		const likes = Array.from({ length: 60 }, (_, i) => ({ item: { title: `Held ${i + 1}`, artist: `Test Artist ${(i % 7) + 1}`, durationMs: 180_000 + i * 1000 }, likedAt: T - 3_600_000 - i * 1000 }));
		await api(A, 'POST', '/api/import', { kind: 'stash-web-library', v: 1, likes, playlists: [], history: [] });
		await until('77 likes on both', async () => {
			await both(A, B);
			const [a, b] = [(await liked(A)).length, (await liked(B)).length];
			return a === 77 && b === 77 ? true : { a, b };
		}, 60_000);
		for (const r of (await liked(A)).filter((r) => r.title.startsWith('Held '))) await api(A, 'POST', '/api/tracks/like', { id: r.id, liked: false });
		const m = await api(A, 'POST', '/api/mirror/sync', {});
		heldN = m.heldRemovals ?? (await api(A, 'GET', '/api/mirror')).heldRemovals;
		check(heldN === 60, `held ${heldN}`);
		await yourStash(pa, A);
		const card = pa.locator('.st-ask', { hasText: 'Unlikes waiting' });
		await card.waitFor({ timeout: 20000 });
		check((await card.textContent()).includes('holding 60 unlikes'), 'the card says 60');
		await card.getByRole('button', { name: 'Keep the likes' }).click();
		await toast(pa, 'Your likes are kept.');
		await until('nothing held, 77 likes on Desk PC', async () => {
			await sync(A);
			const [h, a] = [(await api(A, 'GET', '/api/mirror')).heldRemovals, (await liked(A)).length];
			return h === 0 && a === 77 ? true : { h, a };
		});
		await both(A, B);
		check((await liked(B)).length === 77, `Studio Laptop has ${(await liked(B)).length}`);
		return 'held 60, kept: 77 on both';
	});

	await step('[Desk PC] held unlikes again; "Send the unlikes" sends them to Studio Laptop', async () => {
		for (const r of (await liked(A)).filter((r) => r.title.startsWith('Held '))) await api(A, 'POST', '/api/tracks/like', { id: r.id, liked: false });
		await api(A, 'POST', '/api/mirror/sync', {});
		check((await api(A, 'GET', '/api/mirror')).heldRemovals === 60, 'not held');
		await yourStash(pa, A);
		const card = pa.locator('.st-ask', { hasText: 'Unlikes waiting' });
		await card.waitFor({ timeout: 20000 });
		await card.getByRole('button', { name: 'Send the unlikes' }).click();
		await toast(pa, 'The unlikes went to your other devices.');
		await until('17 likes on both', async () => {
			await both(A, B);
			const [a, b] = [(await liked(A)).length, (await liked(B)).length];
			return a === 17 && b === 17 ? true : { a, b };
		}, 60_000);
	});

	await step('[Desk PC] sign out another device: Studio Laptop is signed out, its library stays', async () => {
		const before = (await liked(B)).length;
		await yourStash(pa, A);
		await pa.locator('.dev-list .set-row', { hasText: 'Studio Laptop' }).getByRole('button', { name: 'Sign out' }).click();
		await pa.locator('.dev-ask').getByRole('button', { name: 'Sign out' }).click();
		await toast(pa, 'Signed out Stash on Studio Laptop');
		await until('Studio Laptop signed out', async () => {
			await sync(B);
			await api(B, 'POST', '/api/link/refresh', {}).catch(() => {});
			const v = await account(B);
			return v.signedIn ? { signedIn: v.signedIn } : true;
		});
		check((await liked(B)).length === before, 'its likes went');
	});

	await step('[Studio Laptop] signs in again with the changed password', async () => {
		page = pb;
		await signInWindow(pb, B, NAME, { password: PW3 });
		await dialog(pb).getByRole('heading', { name: /Welcome back/ }).waitFor({ timeout: 45000 });
		if (await dialog(pb).getByRole('heading', { name: 'This computer has likes too' }).count()) throw new Error('asked about likes again');
		await cta(pb).click();
		check((await account(B)).signedIn, 'not signed in');
	});

	await step('[Desk PC] sign out everywhere: Studio Laptop signed out, a new password, a new code (registered)', async () => {
		page = pa;
		// Each Your Stash page load reads the account from the service (about 10 a minute allowed): wait on the core's own
		// device list instead of reloading the page, after a minute for the earlier loads to age out.
		await sleep(61_000);
		await until('two devices listed', async () => {
			const v = await api(A, 'POST', '/api/link/refresh', {});
			return v.devices.some((d) => d.name.includes('Studio Laptop')) ? true : v.devices.map((d) => d.name);
		});
		await yourStash(pa, A);
		await pa.locator('.set-ctl button', { hasText: 'Sign out everywhere' }).click();
		await pa.locator('#st-ev-pw').fill(PW4);
		await pa.locator('form.st-ask button[type=submit]').click();
		await toast(pa, 'Signed out everywhere else');
		await pa.locator('.st-code').waitFor({ timeout: 20000 });
		await pa.getByRole('button', { name: "I've saved it" }).click();
		await toast(pa, 'Recovery code saved');
		const v = await account(A);
		check(v.signedIn && v.recovery === true, J({ signedIn: v.signedIn, recovery: v.recovery }));
		await until('Studio Laptop signed out', async () => {
			await sync(B);
			await api(B, 'POST', '/api/account/refresh', {}).catch(() => {});
			const b = await account(B);
			return !b.signedIn || b.stale ? true : { signedIn: b.signedIn, stale: b.stale };
		});
	});

	await step('[Desk PC] delete account: signed out, the invitation back, the library kept', async () => {
		const before = (await liked(A)).length;
		await yourStash(pa, A);
		await pa.locator('.st-del').click();
		await pa.locator('#st-del-pw').fill(PW4);
		await pa.locator('.st-ask button.danger').click();
		await toast(pa, 'Your Stash account is deleted');
		await pa.locator('.join').waitFor({ timeout: 20000 });
		check(!(await account(A)).signedIn, 'still signed in');
		check((await liked(A)).length === before, 'likes went');
		const tried = await fetch(`${B.base}/api/account/signin`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: J({ name: NAME, password: PW4 }) });
		check(tried.status !== 200, 'the deleted account still signs in');
		return `${before} likes kept`;
	});
} finally {
	await browser.close().catch(() => {});
	for (const c of children) c.kill();
	await sleep(500);
	for (const e of errors) console.log(`page error: ${e}`);
	console.log(failures ? `${failures} FAILED` : 'ALL PASSED');
	process.exitCode = failures ? 1 : 0;
}
