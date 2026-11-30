#!/usr/bin/env node
/**
 * Stash accounts' mirror between this computer and the web player, on a real sync service run locally (never the deployed one),
 * the player driven in a headless browser (Playwright's own Chromium, a fresh profile): desktop plan 2026-11-29 §5, step 8.
 *
 *   a test core with a library of its own makes the account; the player signs in with the name and the password and shows the
 *   computer's likes, its playlist and its play; the player unlikes a song and renames the playlist, and the computer takes
 *   both; the computer likes a song and deletes the playlist ("every device"), and the player shows both.
 *
 *   wrangler dev --ip 127.0.0.1 --port 8796 --var PLAYER_KEY:dev-key --var ACCOUNT_SALT_KEY:dev-salt-key --persist-to <fresh>
 *   (in the web player) VITE_STASH_LINK=1 VITE_STASH_ACCOUNT=1 SYNC_API_URL=http://127.0.0.1:8796 SYNC_PLAYER_KEY=dev-key \
 *     SYNC_ACCOUNTS=1 STASH_VITE_PORT=5183 npx vite dev
 *   WEB=<the web player's checkout, for its Playwright> STASHD=<…/stashd(.exe)> SCRATCH=<a scratch folder> \
 *     [BASE=http://127.0.0.1:5183] [SHOTS=<dir>] [CHROMIUM=<a Playwright Chromium's executable>] node scripts/mirror-web.e2e.mjs
 *
 * The test core runs on a scratch library (its downloads folder set to a scratch folder before its first start), with
 * STASH_ACCOUNTS=1, STASH_NO_PHONE=1 and STASH_SYNC_URL=SYNC, on a free port, and is stopped at the end. PASS or FAIL per step,
 * exit 1 on any FAIL.
 */
import { spawn, spawnSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { createRequire } from 'node:module';
import { createServer } from 'node:net';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

const { WEB, STASHD, SCRATCH } = process.env;
if (!WEB || !STASHD || !SCRATCH) {
	console.error('Set WEB (the web player checkout), STASHD (the stashd binary) and SCRATCH (a scratch folder)');
	process.exit(2);
}
const SYNC = (process.env.SYNC ?? 'http://127.0.0.1:8796').replace(/\/$/, '');
const BASE = (process.env.BASE ?? 'http://127.0.0.1:5183').replace(/\/$/, '');
for (const u of [SYNC, BASE]) {
	if (!/^http:\/\/(127\.0\.0\.1|localhost):/.test(u)) {
		console.error(`Local services only: ${u}`);
		process.exit(2);
	}
}
const SHOTS = process.env.SHOTS ?? '';
const { chromium } = createRequire(join(WEB, 'package.json'))('@playwright/test');

const PW = 'violet tram seven kettle';
const NAME = `mw_${Math.random().toString(36).slice(2, 10)}`;
const T = Date.now();
const J = (v) => JSON.stringify(v);

let failures = 0;
let stepNo = 0;
let stop = false;
async function step(who, what, fn) {
	stepNo++;
	const head = `${String(stepNo).padStart(2)}. [${who}] ${what}`;
	if (stop) {
		failures++;
		console.log(`SKIP ${head}`);
		return;
	}
	try {
		const note = await fn();
		console.log(`PASS ${head}${note ? `  (${note})` : ''}`);
	} catch (e) {
		failures++;
		stop = true;
		console.log(`FAIL ${head}\n       ${String(e?.message ?? e).split('\n').slice(0, 8).join('\n       ')}`);
		const said = coreLog().trim();
		if (said) console.log(`       the test core said:\n${said.split('\n').slice(-12).map((l) => `         ${l}`).join('\n')}`);
		if (page && SHOTS) await page.screenshot({ path: join(SHOTS, `fail-${stepNo}.png`) }).catch(() => {});
	}
}
const check = (ok, message) => {
	if (!ok) throw new Error(message);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(what, fn, ms = 60_000) {
	const end = Date.now() + ms;
	let last;
	while (Date.now() < end) {
		last = await fn();
		if (last === true) return;
		await sleep(1_000);
	}
	throw new Error(`never: ${what}${last && last !== true ? ` (last: ${last})` : ''}`);
}

// ---------------------------------------------------------------- the test core

const freePort = () =>
	new Promise((res, rej) => {
		const s = createServer();
		s.once('error', rej);
		s.listen(0, '127.0.0.1', () => {
			const { port } = s.address();
			s.close(() => res(port));
		});
	});

let child = null;
let log = '';
const coreLog = () => log;
async function startCore(tag) {
	const dir = join(SCRATCH, tag);
	rmSync(dir, { recursive: true, force: true });
	mkdirSync(join(dir, 'Music'), { recursive: true });
	mkdirSync(join(dir, 'empty'), { recursive: true });
	const db = join(dir, 'library.db');
	const made = spawnSync(STASHD, ['scan', '--db', db, join(dir, 'empty')], { encoding: 'utf8' });
	check(made.status === 0, `stashd scan: ${made.stderr}`);
	const lib = new DatabaseSync(db);
	lib.prepare('INSERT INTO settings(key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value').run('downloads.folder', join(dir, 'Music'));
	lib.close();
	const port = await freePort();
	const env = { ...process.env, STASH_ACCOUNTS: '1', STASH_NO_PHONE: '1', STASH_SYNC_URL: SYNC };
	delete env.STASH_PHONE_FOLDER;
	child = spawn(STASHD, ['serve', '--db', db, '--port', String(port), '--no-audio', '--no-youtube'], { env, stdio: ['ignore', 'ignore', 'pipe'] });
	child.stderr.on('data', (b) => (log = (log + b).slice(-4000)));
	const base = `http://127.0.0.1:${port}`;
	for (let i = 0; i < 100; i++) {
		try {
			const r = await fetch(`${base}/api/account`);
			if (r.ok && (await r.json()).available === true) return { base };
		} catch {
			/* not up yet */
		}
		await sleep(200);
	}
	throw new Error(`the test core never answered: ${log}`);
}
async function core(c, method, path, body) {
	const res = await fetch(c.base + path, { method, headers: body ? { 'content-type': 'application/json' } : {}, body: body ? JSON.stringify(body) : undefined });
	const text = await res.text();
	return { status: res.status, body: text ? JSON.parse(text) : null };
}
const ok = (r, what) => {
	check(r.status === 200, `${what}: HTTP ${r.status} ${J(r.body)}`);
	return r.body;
};
async function synced(c) {
	const v = ok(await core(c, 'POST', '/api/mirror/sync', {}), 'mirror sync');
	check(v.outcome === 'done', `the run ended ${v.outcome}: ${v.message ?? ''}`);
	return v;
}
const liked = async (c) => ok(await core(c, 'GET', '/api/liked?offset=0&limit=200'), 'liked').rows.map((r) => r.title).sort();
const playlists = async (c) => ok(await core(c, 'GET', '/api/playlists'), 'playlists').rows;

// ---------------------------------------------------------------- the player

let browser = null;
let page = null;
const dialog = () => page.locator('dialog.af');
const cta = () => dialog().locator('.af-cta:not(.glass)').first();
async function rows(tab) {
	await page.goto(`${BASE}/library?tab=${tab}`, { waitUntil: 'load' });
	await page.locator('header.head').waitFor();
	await sleep(500);
	return page.locator('.trk-row .trk-hit').evaluateAll((els) => els.map((e) => e.getAttribute('aria-label') ?? ''));
}
const songsIn = (labels) => labels.map((l) => l.replace(/^(Play|Request) /, '').replace(/ by .*$/, '')).sort();
async function cards() {
	await page.goto(`${BASE}/library?tab=playlists`, { waitUntil: 'load' });
	await page.locator('header.head').waitFor();
	await sleep(500);
	return page.locator('.cards a.card').evaluateAll((els) => els.map((e) => ({ href: e.getAttribute('href'), text: e.textContent?.trim() ?? '' })));
}
/** The player's mirror runs 2 s after the page starts: a reload is a run. */
async function playerRun() {
	await page.reload({ waitUntil: 'load' });
	await sleep(6_000);
}

const WINDOWLICKER = { title: 'Windowlicker', artist: 'Aphex Twin', durationMs: 366000 };
const TEARDROP = { title: 'Teardrop', artist: 'Massive Attack', durationMs: 330000 };
const XTAL = { title: 'Xtal', artist: 'Aphex Twin', durationMs: 294000 };

let A;
try {
	await step('computer', 'a test core with a library of its own (2 likes, a playlist, a play) makes the account and mirrors', async () => {
		A = await startCore('mirror-web-a');
		const file = {
			kind: 'stash-web-library', v: 1,
			likes: [{ item: WINDOWLICKER, likedAt: T - 86_400_000 }, { item: TEARDROP, likedAt: T - 80_000_000 }],
			playlists: [{ id: 'pc1', name: 'Desk list', items: [WINDOWLICKER, XTAL], createdAt: T - 86_400_000 }],
			history: [{ item: XTAL, playedAt: T - 7_200_000 }]
		};
		const r = await fetch(`${A.base}/api/import`, { method: 'POST', body: JSON.stringify(file) });
		check(r.status === 200, `import: HTTP ${r.status}`);
		const v = ok(await core(A, 'POST', '/api/account/create', { name: NAME, password: PW, share: true }), 'create');
		check(v.signedIn === true, J(v));
		const m = await synced(A);
		check(m.question === null, `asked: ${J(m.question)}`);
		return `joined ${J(m.joined)}`;
	});

	await step('player', 'signs in with the name and the password in a headless browser', async () => {
		// Playwright's own Chromium (CHROMIUM: another build of it, when this Playwright's isn't downloaded), a fresh profile.
		browser = await chromium.launch({ headless: true, ...(process.env.CHROMIUM ? { executablePath: process.env.CHROMIUM } : {}) });
		const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: 'dark', reducedMotion: 'reduce' });
		page = await ctx.newPage();
		page.on('pageerror', (e) => console.log(`       (page error: ${e.message})`));
		await page.goto(BASE + '/', { waitUntil: 'load' });
		await page.locator('header.head').waitFor({ timeout: 60_000 });
		await page.locator('header.head button:has-text("Sign in")').first().click();
		await dialog().getByRole('button', { name: 'I have an account' }).click();
		await dialog().locator('#af-in-name').fill(NAME);
		await dialog().locator('#af-in-pw').fill(PW);
		await dialog().locator('#af-in-pw').press('Enter');
		await dialog().getByRole('heading', { name: /Welcome back, / }).waitFor({ timeout: 90_000 });
		await cta().click();
		await dialog().waitFor({ state: 'detached' });
	});

	await step('player', 'shows the computer’s likes, its playlist with its songs, and its play in History', async () => {
		let likes = [];
		await until('the likes are in the player', async () => {
			likes = songsIn(await rows('likes'));
			return J(likes) === J(['Teardrop', 'Windowlicker']) || J(likes);
		});
		const desk = (await cards()).find((c) => c.text.includes('Desk list'));
		check(desk, `no Desk list: ${J(await cards())}`);
		await page.goto(BASE + desk.href, { waitUntil: 'load' });
		await page.locator('h1.alb-title').waitFor();
		const items = songsIn(await page.locator('.trk-row .trk-hit').evaluateAll((els) => els.map((e) => e.getAttribute('aria-label') ?? '')));
		check(J(items) === J(['Windowlicker', 'Xtal']), `Desk list ${J(items)}`);
		const history = songsIn(await rows('history'));
		check(history.includes('Xtal'), `history ${J(history)}`);
		if (SHOTS) await page.screenshot({ path: join(SHOTS, 'web-history.png') });
	});

	await step('player', 'unlikes Teardrop and renames the playlist; the computer takes both', async () => {
		await rows('likes');
		await page.getByRole('button', { name: 'More for Teardrop' }).click();
		await page.getByRole('menuitem', { name: 'Remove from Likes' }).click();
		await until('Teardrop leaves the player’s likes', async () => !songsIn(await rows('likes')).includes('Teardrop') || 'still there');
		const desk = (await cards()).find((c) => c.text.includes('Desk list'));
		await page.goto(BASE + desk.href, { waitUntil: 'load' });
		await page.getByRole('button', { name: 'Rename playlist' }).click();
		await page.locator('form.rename input[aria-label="Playlist name"]').fill('Desk list (web)');
		await page.locator('form.rename input[aria-label="Playlist name"]').press('Enter');
		await page.locator('h1.alb-title', { hasText: 'Desk list (web)' }).waitFor();
		await until('the computer has both changes', async () => {
			await synced(A);
			const l = await liked(A);
			const names = (await playlists(A)).map((p) => p.name);
			return (J(l) === J(['Windowlicker']) && names.includes('Desk list (web)')) || J({ l, names });
		}, 90_000);
	});

	await step('computer', 'likes Xtal and deletes the playlist (“every device”); the player shows both', async () => {
		const pl = (await playlists(A)).find((p) => p.name === 'Desk list (web)');
		const how = ok(await core(A, 'GET', `/api/mirror/removal/${pl.id}`), 'removal');
		check(how.how === 'allDevices' && how.send === true, J(how));
		ok(await core(A, 'POST', `/api/playlists/${pl.id}/delete`, {}), 'delete');
		const xtal = ok(await core(A, 'GET', '/api/tracks?offset=0&limit=200'), 'tracks').rows.find((r) => r.title === 'Xtal');
		ok(await core(A, 'POST', '/api/tracks/like', { id: xtal.id, liked: true }), 'like');
		await synced(A);
		await until('the player has both changes', async () => {
			await playerRun();
			const l = songsIn(await rows('likes'));
			const c = (await cards()).map((x) => x.text);
			return (J(l) === J(['Windowlicker', 'Xtal']) && !c.some((t) => t.includes('Desk list'))) || J({ l, c });
		}, 90_000);
		if (SHOTS) await page.screenshot({ path: join(SHOTS, 'web-after.png') });
	});

	await step('computer', 'deletes the account; the library keeps its likes', async () => {
		const v = ok(await core(A, 'POST', '/api/account/delete', { password: PW }), 'delete');
		check(v.signedIn === false, J(v));
		check(J(await liked(A)) === J(['Windowlicker', 'Xtal']), J(await liked(A)));
	});
} finally {
	if (browser) await browser.close();
	if (child) child.kill();
}
console.log(failures ? `\n${failures} step(s) FAILED or skipped` : `\nall ${stepNo} steps passed`);
process.exit(failures ? 1 : 0);
