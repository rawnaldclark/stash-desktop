#!/usr/bin/env node
// Accounts plan A4 step 9 captures: every account state of the desktop window, against test cores on scratch libraries and the LOCAL sync
// Worker (http://127.0.0.1:8796), in headless Playwright Chromium. A few states no test core can reach on demand (a lost
// create's "maybe mine", D17's old link, a stale key, an unfinished reset, a phone's code) are the core's real answer with
// one field changed, and say so in their file name ("-mock").
// ENV is the folder scripts/accounts-window-fixtures.mjs fills. Each size makes one account (the local Worker allows 10 a day).
//   WEB=<checkout with @playwright/test> STASHD=<stashd.exe> ENV=<fixtures folder> SHOTS=<dir> UI=<apps/desktop/ui/dist>
//   CHROMIUM=<a Playwright Chromium's executable> [ONLY=wide,narrow,short,tiny,low] node scripts/accounts-window-shots.mjs
import { spawn } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync } from 'node:fs';
import { createRequire } from 'node:module';
import { createServer } from 'node:net';
import { join } from 'node:path';

const { WEB, STASHD, ENV, SHOTS, UI, CHROMIUM } = process.env;
if (!WEB || !STASHD || !ENV || !SHOTS || !UI) throw new Error('WEB, STASHD, ENV, SHOTS, UI');
const SYNC = 'http://127.0.0.1:8796';
const { chromium } = createRequire(join(WEB, 'package.json'))('@playwright/test');
mkdirSync(SHOTS, { recursive: true });

const PW = 'violet tram seven kettle';
const PW2 = 'harbour lantern ninety two';
const SIZES = [
	['wide', { width: 1280, height: 800 }, true],
	['narrow', { width: 640, height: 800 }, true],
	['short', { width: 1280, height: 560 }, false],
	['tiny', { width: 640, height: 440 }, false],
	['low', { width: 1100, height: 420 }, false]
].filter(([n]) => !process.env.ONLY || process.env.ONLY.split(',').includes(n));

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const notes = [];
const note = (s) => {
	notes.push(s);
	console.log(s);
};
const children = [];
let taken = 0;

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

async function startCore(tag, lib, computer) {
	const dir = join(ENV, 'runs', tag);
	rmSync(dir, { recursive: true, force: true });
	mkdirSync(dir, { recursive: true });
	for (const f of ['library.db', 'library.db-wal', 'library.db-shm']) if (existsSync(join(ENV, lib, f))) copyFileSync(join(ENV, lib, f), join(dir, f));
	const port = await freePort();
	// A made-up computer name: the device list shows only test names.
	const env = { ...process.env, STASH_ACCOUNTS: '1', STASH_NO_PHONE: '1', STASH_SYNC_URL: SYNC, COMPUTERNAME: computer };
	delete env.STASH_PHONE_FOLDER;
	const file = join(dir, 'recovery.txt');
	const child = spawn(STASHD, ['serve', '--db', join(dir, 'library.db'), '--port', String(port), '--ui', UI, '--no-audio', '--no-youtube', '--recovery-file-to', file], {
		env,
		stdio: ['ignore', 'ignore', 'pipe']
	});
	let log = '';
	child.stderr.on('data', (b) => (log = (log + b).slice(-4000)));
	children.push(child);
	const base = `http://127.0.0.1:${port}`;
	for (let i = 0; i < 150; i++) {
		try {
			const r = await fetch(`${base}/api/account`);
			if (r.ok && (await r.json()).available === true) return { base, file, dir, child, log: () => log };
		} catch {
			/* not up yet */
		}
		await sleep(200);
	}
	throw new Error(`the test core never answered: ${log}`);
}
async function api(c, method, path, body) {
	const r = await fetch(c.base + path, { method, headers: body ? { 'content-type': 'application/json' } : {}, body: body ? JSON.stringify(body) : undefined });
	const text = await r.text();
	if (!r.ok) throw new Error(`${method} ${path}: HTTP ${r.status} ${text.slice(0, 300)}`);
	return text ? JSON.parse(text) : null;
}
const tracksOf = async (c) => (await api(c, 'GET', '/api/tracks?offset=0&limit=200')).rows;

/** A: likes most of its songs (the covers of the ring and the walls), and a playlist. B: likes of its own, and plays. */
async function seed(A, B) {
	const a = await tracksOf(A);
	for (const t of a.slice(0, 13).reverse()) await api(A, 'POST', '/api/tracks/like', { id: t.id, liked: true });
	const made = await api(A, 'POST', '/api/playlists', { name: 'Late Night' });
	const pl = made.id ?? made.playlists.find((p) => p.name === 'Late Night').id;
	await api(A, 'POST', `/api/playlists/${pl}/add`, { ids: a.slice(2, 9).map((t) => t.id) });
	const b = await tracksOf(B);
	for (const t of b.slice(0, 4)) await api(B, 'POST', '/api/tracks/like', { id: t.id, liked: true });
	// Plays on B: two of A's songs (A has the files: its own covers) and one of B's.
	const now = Date.now();
	const d = (t) => ({ title: t.title, artist: t.artist, album: t.album ?? undefined, durationMs: t.duration_ms });
	const history = [
		{ item: d(a[3]), playedAt: now - 20 * 60_000 },
		{ item: d(b[1]), playedAt: now - 45 * 60_000 },
		{ item: d(a[6]), playedAt: now - 3 * 3_600_000 }
	];
	await api(B, 'POST', '/api/import', { kind: 'stash-web-library', v: 1, likes: [], playlists: [], history });
	return pl;
}

// ------------------------------------------------------------------------------------------------ the window

const dialog = (p) => p.locator('dialog.af');
const cta = (p) => dialog(p).locator('.af-cta:not(.glass):visible').first();

/** One capture. In the flow, it checks the step's main button is wholly in the window; anywhere, that nothing runs off sideways. */
async function shot(p, name, tag, flow = false) {
	await p.mouse.move(0, 0);
	await p.waitForTimeout(500);
	const vp = p.viewportSize();
	const wide = await p.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
	if (wide > 1) note(`  ! ${tag} ${name}: the page is ${wide}px wider than the window`);
	if (flow && (await cta(p).count())) {
		const b = await cta(p).boundingBox();
		const inside = b && b.y >= 0 && b.x >= 0 && b.y + b.height <= vp.height + 0.5 && b.x + b.width <= vp.width + 0.5;
		if (!inside) note(`  ! ${tag} ${name}: main button not wholly in the window (${JSON.stringify(b)})`);
		else note(`  ok ${tag} ${name}: main button in the window (bottom ${Math.round(b.y + b.height)} of ${vp.height})`);
	}
	await p.screenshot({ path: join(SHOTS, `${name}-${tag}.png`) });
	taken++;
}
/** A mocked state: the core's real answer to `path` with `patch` laid over it (for the account, its refresh's answer too). */
async function patched(p, path, patch) {
	const paths = path === '/api/account' ? [path, '/api/account/refresh'] : [path];
	for (const one of paths) await p.route(`**${one}`, async (route) => {
		if (one === path && route.request().method() !== 'GET') return route.continue();
		const r = await route.fetch();
		const json = await r.json();
		await route.fulfill({ response: r, json: { ...json, ...patch } });
	});
}
async function unpatch(p, path) {
	for (const one of path === '/api/account' ? [path, '/api/account/refresh'] : [path]) await p.unroute(`**${one}`);
}
async function settings(p, c, part = 'stash') {
	await p.goto(`${c.base}/settings?c=${part}`, { waitUntil: 'load' });
	await p.locator('header.head').waitFor();
	await p.waitForTimeout(1200);
}

async function run([tag, viewport, full]) {
	note(`== ${tag} ${viewport.width}x${viewport.height}`);
	const A = await startCore(`cap-${tag}-a`, 'pc-a', 'Desk PC');
	const B = await startCore(`cap-${tag}-b`, 'pc-b', 'Studio Laptop');
	const pl = await seed(A, B);
	const NAME = `desk_${Math.random().toString(36).slice(2, 8)}`;
	const NAME2 = `${NAME}x`;
	const browser = await chromium.launch({ headless: true, ...(CHROMIUM ? { executablePath: CHROMIUM } : {}) });
	const errors = [];
	const ctx = (o = {}) => browser.newContext({ viewport, colorScheme: 'dark', reducedMotion: 'reduce', ...o });
	const open = async (c) => {
		const cx = await ctx();
		// The test core runs without sound and says so in a toast on every load: not part of what is looked at.
		await cx.addInitScript(() => {
			new MutationObserver(() => {
				for (const t of document.querySelectorAll('.toast')) if (t.textContent?.includes('this core runs without a player')) t.closest('.toast')?.setAttribute('hidden', '');
			}).observe(document, { subtree: true, childList: true, characterData: true });
		});
		const p = await cx.newPage();
		p.on('pageerror', (e) => errors.push(`${tag}: ${e.message}`));
		await p.goto(c.base + '/', { waitUntil: 'load' });
		await p.locator('header.head').waitFor();
		await p.locator('.ap').waitFor({ timeout: 20000 });
		await p.waitForTimeout(1200);
		return p;
	};
	try {
		// ---------------------------------------------------------------- A: signed out, makes the account
		const pa = await open(A);
		if (full) {
			await shot(pa, '00-header-signed-out', tag);
			await settings(pa, A);
			await pa.locator('.join').waitFor();
			await shot(pa, '01-settings-signed-out', tag);
			await pa.locator('.join').getByRole('button', { name: 'Create your Stash' }).click();
		} else await pa.locator('.ap').click();
		await dialog(pa).waitFor();
		await pa.waitForTimeout(700);
		if (full) {
			// The invitation's own button opened the sign-up at the name; the pill opens the start.
			await dialog(pa).locator('.af-x').click();
			await pa.locator('.ap').click();
			await dialog(pa).waitFor();
			await pa.waitForTimeout(700);
		}
		if (await dialog(pa).getByRole('button', { name: 'Create your Stash' }).count()) {
			await shot(pa, '10-start', tag, true);
			await dialog(pa).getByRole('button', { name: 'Create your Stash' }).click();
		}
		await dialog(pa).locator('#af-name').waitFor();
		await shot(pa, '11-name-empty', tag, true);
		await dialog(pa).locator('#af-name').fill('stash');
		await shot(pa, '12-name-taken', tag, true);
		await dialog(pa).locator('#af-name').fill(NAME);
		await shot(pa, '13-name-good', tag, true);
		await cta(pa).click();
		await dialog(pa).locator('#af-pw').waitFor();
		await shot(pa, '14-password-empty', tag, true);
		await dialog(pa).locator('#af-pw').fill('violet');
		await shot(pa, '15-password-short', tag, true);
		await dialog(pa).locator('#af-pw').fill('qwertyuiop');
		await shot(pa, '16-password-common', tag, true);
		await dialog(pa).locator('#af-pw').fill(PW);
		await shot(pa, '17-password-good', tag, true);
		await cta(pa).click();
		await dialog(pa).locator('.af-opt.first').waitFor();
		await shot(pa, '18-listening-nothing-picked', tag, true);
		await dialog(pa).locator('.af-opt.hush').click();
		await shot(pa, '19-listening-private', tag, true);
		await dialog(pa).locator('.af-opt.first').click();
		await shot(pa, '20-listening-share', tag, true);
		// A create whose answer was lost and then found the name taken (D19): mocked once, the name step says it may be theirs.
		await pa.route('**/api/account/create', (route) =>
			route.fulfill({ status: 409, json: { code: 'taken', message: 'That name is taken. If you just made this account, sign in with it.', maybeMine: true } })
		);
		await cta(pa).click();
		await dialog(pa).locator('#af-name').waitFor();
		await pa.unroute('**/api/account/create');
		if (full) await shot(pa, '12b-name-taken-maybe-mine-mock', tag, true);
		await dialog(pa).locator('#af-name').fill(NAME2);
		await cta(pa).click();
		await dialog(pa).locator('#af-pw').waitFor();
		const kept = await dialog(pa).locator('#af-pw').inputValue();
		note(`  ${kept === PW ? 'ok' : '!'} ${tag}: after a taken name the password ${kept === PW ? 'is kept' : 'was not kept'} (D19)`);
		if (full) await shot(pa, '17b-password-kept-after-taken', tag, true);
		await cta(pa).click();
		await dialog(pa).locator('.af-opt.first').waitFor();
		if (!(await dialog(pa).locator('.af-opt.first.on').count())) await dialog(pa).locator('.af-opt.first').click();
		await cta(pa).click();
		await dialog(pa).locator('.af-grid').waitFor({ timeout: 30000 });
		const code = (await dialog(pa).locator('.af-grid span').allTextContents()).join('');
		await shot(pa, '21-recovery-code', tag, true);
		await dialog(pa).getByRole('button', { name: 'Save file' }).click();
		await dialog(pa).locator('p.af-say[role=status]', { hasText: 'Saved as a file' }).waitFor({ timeout: 10000 });
		const saved = existsSync(A.file) ? readFileSync(A.file, 'utf8') : '';
		note(`  ${saved.includes(NAME2) && saved.replace(/-/g, '').includes(code) ? 'ok' : '!'} ${tag}: "Save file" wrote the code and the name to the chosen file`);
		if (full) await shot(pa, '21b-recovery-saved-as-file', tag, true);
		await dialog(pa).getByRole('button', { name: 'Skip for now' }).click();
		await shot(pa, '22-recovery-skip-warning', tag, true);
		await cta(pa).click(); // I've saved it
		await dialog(pa).getByRole('heading', { name: /You're in/ }).waitFor({ timeout: 30000 });
		await shot(pa, '23-you-are-in', tag, true);
		await cta(pa).click();
		await dialog(pa).waitFor({ state: 'detached' });
		await pa.locator('.ap.in').waitFor();
		await pa.waitForTimeout(800);
		if (full) {
			await shot(pa, '30-header-signed-in', tag);
			await settings(pa, A);
			await pa.locator('.me-card').waitFor();
			await pa.waitForTimeout(1500);
			await shot(pa, '31-settings-signed-in', tag);
			await pa.locator('.st-foot').scrollIntoViewIfNeeded();
			await shot(pa, '32-settings-signing-in', tag);
			await pa.locator('.set-ctl button', { hasText: 'Change' }).click();
			await pa.locator('#st-new-pw').fill('a new one for the shot');
			await pa.locator('#st-new-pw').scrollIntoViewIfNeeded();
			await shot(pa, '33-settings-change-password', tag);
			await pa.locator('.set-ctl button', { hasText: 'New code' }).click();
			await pa.locator('.st-code').waitFor();
			await pa.locator('.st-code').scrollIntoViewIfNeeded();
			await shot(pa, '34-settings-new-recovery-code', tag);
			await pa.locator('.st-ask button', { hasText: 'Cancel' }).click();
			await pa.locator('.set-ctl button', { hasText: 'Sign out everywhere' }).click();
			await pa.locator('#st-ev-pw').scrollIntoViewIfNeeded();
			await shot(pa, '35-settings-sign-out-everywhere', tag);
			await pa.locator('.st-ask button', { hasText: 'Cancel' }).click();
			await pa.locator('.me-pill').click();
			await pa.locator('#st-out-q').waitFor();
			await pa.locator('.me-card').scrollIntoViewIfNeeded();
			await shot(pa, '36-settings-sign-out-this-computer', tag);
			await pa.locator('.st-ask button', { hasText: 'Cancel' }).click();
			await settings(pa, A, 'phone');
			await shot(pa, '37-your-phone-signed-in', tag);
			await pa.goto(`${A.base}/playlist/${pl}`, { waitUntil: 'load' });
			await pa.locator('button[aria-label="Delete playlist"]').click();
			await pa.locator('.del-where').waitFor({ timeout: 10000 });
			await shot(pa, '38-playlist-delete-in-account', tag);
			await pa.getByRole('button', { name: 'Keep it' }).click();
		}

		// ---------------------------------------------------------------- B: another computer with likes of its own signs in
		const pb = await open(B);
		if (!full) {
			// D17 at this size too: B as if linked to a phone the old way; the confirm, then on to the real sign-in.
			await patched(pb, '/api/account', { linkedOldWay: true, phoneName: 'Pixel 6' });
			await pb.reload({ waitUntil: 'load' });
			await pb.locator('.ap').waitFor();
		}
		await pb.locator('.ap').click();
		await dialog(pb).waitFor();
		await pb.waitForTimeout(700);
		await dialog(pb).getByRole('button', { name: 'I have an account' }).click();
		await dialog(pb).locator('#af-in-name').waitFor();
		await shot(pb, '40-sign-in-empty', tag, true);
		await dialog(pb).locator('#af-in-name').fill(NAME2);
		if (full) {
			await dialog(pb).locator('#af-in-pw').fill('not the password');
			await shot(pb, '41-sign-in-filled', tag, true);
			await dialog(pb).locator('#af-in-pw').press('Enter');
			await dialog(pb).locator('.af-say.bad').waitFor({ timeout: 30000 });
			await shot(pb, '42-sign-in-wrong-password', tag, true);
			await dialog(pb).getByRole('button', { name: /Forgot it/ }).click();
			await dialog(pb).locator('#af-in-code').fill(code.toLowerCase());
			await shot(pb, '43-sign-in-recovery-code', tag, true);
			let release;
			const held = new Promise((r) => (release = r));
			await pb.route('**/api/account/signin', async (route) => {
				await held;
				await route.continue();
			});
			await dialog(pb).locator('#af-in-code').press('Enter');
			await dialog(pb).getByRole('heading', { name: 'Opening your Stash' }).waitFor();
			await shot(pb, '44-opening', tag, true);
			release();
			await dialog(pb).locator('#af-new-pw').waitFor({ timeout: 30000 });
			await pb.unroute('**/api/account/signin');
			await shot(pb, '45-new-password', tag, true);
			await dialog(pb).locator('#af-new-pw').fill(PW2);
			await shot(pb, '45b-new-password-good', tag, true);
			await cta(pb).click();
		} else {
			await dialog(pb).locator('#af-in-pw').fill(PW);
			await cta(pb).click();
			await dialog(pb).getByRole('heading', { name: 'This computer is linked' }).waitFor({ timeout: 15000 });
			await shot(pb, '39-sign-in-ends-the-old-link-mock', tag, true);
			await cta(pb).click();
		}
		await dialog(pb).getByRole('heading', { name: /This computer has likes too|Welcome back/ }).waitFor({ timeout: 60000 });
		if (await dialog(pb).getByRole('heading', { name: 'This computer has likes too' }).count()) {
			await shot(pb, '46-likes-question', tag, true);
			await dialog(pb).locator('.af-opt.two').click();
			await shot(pb, '47-likes-use-account', tag, true);
			await dialog(pb).locator('.af-opt.first').click();
			await cta(pb).click();
		} else note(`  ! ${tag}: B was not asked about its likes`);
		await dialog(pb).getByRole('heading', { name: /Welcome back/ }).waitFor({ timeout: 60000 });
		await shot(pb, '48-welcome-back', tag, true);
		await cta(pb).click();
		await dialog(pb).waitFor({ state: 'detached' });

		if (full) {
			// ------------------------------------------------------------ A again: two devices, B's password, B's plays
			await api(B, 'POST', '/api/mirror/sync', {}).catch(() => {});
			await api(A, 'POST', '/api/mirror/sync', {}).catch(() => {});
			let two = false;
			for (let i = 0; i < 20 && !two; i++) {
				await settings(pa, A);
				two = (await pa.locator('.dev-list .set-name', { hasText: 'Studio Laptop' }).count()) > 0;
				if (!two) await sleep(2000);
			}
			note(`  ${two ? 'ok' : '!'} ${tag}: A lists Studio Laptop`);
			await pa.waitForTimeout(1500);
			await shot(pa, '50-settings-two-devices-password-changed', tag);
			await pa.locator('.dev-list .set-row', { hasText: 'Studio Laptop' }).getByRole('button', { name: 'Sign out' }).click();
			await pa.locator('#st-rm-q').waitFor();
			await shot(pa, '51-settings-sign-out-another-device', tag);
			await pa.locator('.dev-ask button', { hasText: 'Cancel' }).click();
			await pa.locator('.dev-list .set-row', { hasText: 'This computer' }).getByRole('button', { name: 'Rename' }).click();
			await pa.locator('#st-dev-name').fill('Desk PC upstairs');
			await shot(pa, '52-settings-rename-this-computer', tag);
			await pa.locator('.dev-rename button', { hasText: 'Cancel' }).click();
			let on = 0;
			for (let i = 0; i < 15 && !on; i++) {
				await api(B, 'POST', '/api/mirror/sync', {}).catch(() => {});
				await api(A, 'POST', '/api/mirror/sync', {}).catch(() => {});
				await pa.goto(`${A.base}/library?tab=history`, { waitUntil: 'load' });
				await pa.waitForTimeout(1500);
				on = await pa.locator('.tr-on').count();
				if (!on) await sleep(2000);
			}
			note(`  ${on ? 'ok' : '!'} ${tag}: A's History shows ${on} play(s) "on" another device`);
			await shot(pa, '53-history-played-on-another-device', tag);

			// ------------------------------------------------------------ A: offline, then the states no core reaches on demand
			await api(A, 'POST', '/api/offline', { offline: true });
			await settings(pa, A);
			await shot(pa, '54-settings-offline', tag);
			await api(A, 'POST', '/api/offline', { offline: false });
			await patched(pa, '/api/account', { stale: true });
			await settings(pa, A);
			await shot(pa, '55-settings-stale-key-mock', tag);
			await unpatch(pa, '/api/account');
			await patched(pa, '/api/account', { unfinished: true });
			await settings(pa, A);
			await shot(pa, '56-settings-unfinished-reset-mock', tag);
			await unpatch(pa, '/api/account');
			await patched(pa, '/api/mirror', { heldRemovals: 240 });
			await settings(pa, A);
			await shot(pa, '57-settings-held-unlikes-mock', tag);
			await unpatch(pa, '/api/mirror');
			await patched(pa, '/api/mirror', { question: { kind: 'likes', oneWay: false, here: 230, there: 1284, both: 18, combined: 1496, since: 1, changedSinceAnswer: false } });
			await settings(pa, A);
			await shot(pa, '58-settings-likes-question-mock', tag);
			await unpatch(pa, '/api/mirror');

			// ------------------------------------------------------------ A: deletes the account
			await settings(pa, A);
			await pa.locator('.st-del').click();
			await pa.locator('#st-del-pw').fill(PW2);
			await pa.locator('#st-del-pw').scrollIntoViewIfNeeded();
			await shot(pa, '60-settings-delete-ask', tag);
			await pa.locator('.st-ask button.danger').click();
			await pa.locator('.join').waitFor({ timeout: 30000 });
			await pa.waitForTimeout(800);
			await shot(pa, '61-settings-after-delete', tag);
			await patched(pa, '/api/account', { spaceAccount: NAME2 });
			await settings(pa, A);
			await shot(pa, '62-settings-sign-in-to-finish-mock', tag);
			await unpatch(pa, '/api/account');
			await patched(pa, '/api/account', { linkedOldWay: true, phoneName: 'Pixel 6' });
			await settings(pa, A);
			await pa.locator('.ap').click();
			await dialog(pa).getByRole('button', { name: 'I have an account' }).click();
			await dialog(pa).locator('#af-in-name').fill(NAME2);
			await dialog(pa).locator('#af-in-pw').fill(PW2);
			await cta(pa).click();
			await dialog(pa).getByRole('heading', { name: 'This computer is linked' }).waitFor({ timeout: 15000 });
			await shot(pa, '39-sign-in-ends-the-old-link-mock', tag, true);
			await unpatch(pa, '/api/account');
		} else {
			// The account goes, so the next size's run starts clean.
			await api(A, 'POST', '/api/account/delete', { password: PW });
		}
	} finally {
		await browser.close();
		for (const c of [A, B]) c.child.kill();
		await sleep(500);
		for (const e of errors) note(`  ! page error: ${e}`);
	}
}

try {
	for (const s of SIZES) await run(s);
} finally {
	for (const c of children) if (c.exitCode === null) c.kill();
}
note(`${taken} captures in ${SHOTS}`);
