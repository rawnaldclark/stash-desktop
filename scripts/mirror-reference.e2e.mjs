#!/usr/bin/env node
/**
 * Stash accounts' mirror on this computer against the reference, on a real sync service run locally (never the deployed one):
 * likes, plays and playlists both ways, a delete on every device, the first-merge question, calls past the Worker's 5 s idle
 * close, the computer's rotation and the snapshot it writes after it (desktop plan 2026-11-29 §2, §5, step 8).
 *
 *   a "phone" played by the reference (MP3APK infra/sync-worker `scripts/account-crypto.mjs`) makes the account, writes the
 *   mirror's settings and a batch as the phone app does (plain sync-v1 JSON, sealed by the reference); a test core with a
 *   library of its own signs in, is asked the first-merge question, answers Combine; the phone reads what the computer sent
 *   with the web player's own readers (`src/lib/sync/mirror-wire.ts`) and checks every playlist version against the web's
 *   hash (`hash.ts`); changes both ways; the computer signs the phone out, rotates, and writes the snapshot under the new
 *   key, which a "computer" played by the reference reads (parts, gzip, the web's `readState`), then writes a like the test
 *   core takes.
 *
 *   wrangler dev --ip 127.0.0.1 --port 8796 --var PLAYER_KEY:dev-key --var ACCOUNT_SALT_KEY:dev-salt-key --persist-to <fresh>
 *   REF=<…/infra/sync-worker/scripts/account-crypto.mjs> WEB=<the web player's checkout> STASHD=<…/stashd(.exe)> \
 *     SCRATCH=<a scratch folder> node scripts/mirror-reference.e2e.mjs
 *
 * The web player's TypeScript is loaded as it stands (Node 24 strips the types; extensionless imports are resolved to `.ts`
 * here), read-only. Each test core runs on a scratch library (its downloads folder set to a scratch folder before its first
 * start), with STASH_ACCOUNTS=1, STASH_NO_PHONE=1 and STASH_SYNC_URL=SYNC, on a free port, and is stopped at the end. PASS or
 * FAIL per step, exit 1 on any FAIL.
 */
import { spawn, spawnSync } from 'node:child_process';
import { createHash, webcrypto } from 'node:crypto';
import { mkdirSync, rmSync } from 'node:fs';
import { registerHooks } from 'node:module';
import { createServer } from 'node:net';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { pathToFileURL } from 'node:url';
import { gunzipSync } from 'node:zlib';

const { REF, WEB, STASHD, SCRATCH } = process.env;
if (!REF || !WEB || !STASHD || !SCRATCH) {
	console.error('Set REF (account-crypto.mjs), WEB (the web player checkout), STASHD (the stashd binary) and SCRATCH (a scratch folder)');
	process.exit(2);
}
const SYNC = (process.env.SYNC ?? 'http://127.0.0.1:8796').replace(/\/$/, '');
if (/stashfm\.app|workers\.dev/.test(SYNC)) {
	console.error('Never the deployed sync service: run the Worker locally');
	process.exit(2);
}
const ref = await import(pathToFileURL(REF).href);
registerHooks({
	resolve(spec, ctx, next) {
		try {
			return next(spec, ctx);
		} catch (e) {
			if (spec.startsWith('.')) return next(`${spec}.ts`, ctx);
			throw e;
		}
	}
});
const webFile = (p) => pathToFileURL(join(WEB, 'src/lib', p)).href;
const wire = await import(webFile('sync/mirror-wire.ts'));
const { playlistHash } = await import(webFile('sync/hash.ts'));

const PW = 'violet tram seven kettle';
const ALNUM = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789';
const alnum = (n) => Array.from(ref.random(n), (b) => ALNUM[b % ALNUM.length]).join('');
const NAME = `mir_${Math.random().toString(36).slice(2, 10)}`;
const T = Date.now();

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
		stop = true; // each step builds on the one before
		console.log(`FAIL ${head}\n       ${String(e?.message ?? e).split('\n').slice(0, 8).join('\n       ')}`);
		for (const c of cores) {
			const said = c.log().trim();
			if (said) console.log(`       the test core said:\n${said.split('\n').slice(-12).map((l) => `         ${l}`).join('\n')}`);
		}
	}
}
const check = (ok, message) => {
	if (!ok) throw new Error(message);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const J = (v) => JSON.stringify(v);

// ---------------------------------------------------------------- the reference's devices (they call the service directly)

async function newDevice(type, label) {
	const token = ref.random(32);
	return { type, name: label, id: `d_${alnum(16)}`, token: ref.b64(token), tokenHash: createHash('sha256').update(token).digest('base64url'), ...(await ref.newKeyPair()) };
}
const record = (d) => ({ id: d.id, type: d.type, pub: d.pub, tokenHash: d.tokenHash });
async function call(method, path, { body, dev, ifMatch } = {}) {
	const headers = {};
	if (dev) headers.Authorization = `Stash-Device ${dev.id}:${dev.token}`;
	if (ifMatch !== undefined) headers['If-Match'] = String(ifMatch);
	if (body !== undefined) headers['content-type'] = 'application/json';
	const res = await fetch(SYNC + path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
	const text = await res.text();
	return { status: res.status, body: text ? JSON.parse(text) : null };
}
const expectStatus = (r, status) => check(r.status === status, `HTTP ${r.status}, wanted ${status}: ${J(r.body)}`);

async function refSignIn(name, dev, password) {
	const start = await call('POST', '/v1/account/start', { body: { name } });
	expectStatus(start, 200);
	const pw = await ref.derivePassword(password, start.body.kdf);
	const r = await call('POST', '/v1/account/login', { body: { name, authKey: ref.b64(pw.authKey), device: record(dev) } });
	expectStatus(r, 200);
	const account = await ref.keyPairFromPkcs8(await ref.openVault(pw.wrapKey, r.body.vault, name, 'pw'));
	const doc = await ref.openKey({ spaceId: r.body.spaceId, id: 'acct', privateKey: account.privateKey, pub: account.pub, env: r.body.envelope });
	const p = await ref.accountProof({ spaceId: r.body.spaceId, epoch: doc.epoch, k: doc.k, members: doc.members, account });
	check(p === doc.proof, "the account envelope's proof does not verify with the reference's check");
	return { login: r.body, account, k: ref.unb64(doc.k), epoch: doc.epoch };
}

/** Opens the parts of a snapshot (sync-v1 §3.2: slices of one gzip stream, each sealed raw at `snapshot:{upto}:{i}/{count}`). */
async function openSnapshot(dk, spaceId, upto, envs) {
	const key = await webcrypto.subtle.importKey('raw', dk, 'AES-GCM', false, ['decrypt']);
	const slices = [];
	for (let i = 0; i < envs.length; i++) {
		const e = envs[i];
		const aad = new TextEncoder().encode(`stash-sync/1|${spaceId}|${e.e}|snapshot:${upto}:${i}/${envs.length}`);
		slices.push(Buffer.from(await webcrypto.subtle.decrypt({ name: 'AES-GCM', iv: ref.unb64(e.n), additionalData: aad, tagLength: 128 }, key, ref.unb64(e.c))));
	}
	return JSON.parse(gunzipSync(Buffer.concat(slices)).toString('utf8'));
}

/** The log after `seq`, every page, each entry opened and read by the web player's reader: `[{ seq, device, epoch, ops }]`. */
async function readLog(dev, s, after) {
	const out = [];
	for (;;) {
		const r = await call('GET', `/v1/spaces/${s.spaceId}/log/after/${after}`, { dev });
		expectStatus(r, 200);
		for (const e of r.body.entries) {
			const doc = await ref.open(s.dks[e.env.e], s.spaceId, 'log', e.env);
			const read = wire.readOps(doc);
			check(read.device === e.device, `a batch says it is ${read.device}'s, the server ${e.device}'s`);
			out.push({ seq: e.seq, device: e.device, epoch: e.env.e, ops: read.ops });
			after = e.seq;
		}
		if (!r.body.more) return out;
	}
}

const song = (title, artist, durationMs) => ({ title, artist, ...(durationMs ? { durationMs } : {}) });
const TEARDROP = song('Teardrop', 'Massive Attack', 330000);
const ANGEL = song('Angel', 'Massive Attack', 379000);
const UNFINISHED = song('Unfinished Sympathy', 'Massive Attack', 308000);
const WINDOWLICKER = song('Windowlicker', 'Aphex Twin', 366000);
const XTAL = song('Xtal', 'Aphex Twin', 294000);
const titles = (items) => (items ?? []).map((i) => i.title);

// ---------------------------------------------------------------- the test cores

const freePort = () =>
	new Promise((res, rej) => {
		const s = createServer();
		s.once('error', rej);
		s.listen(0, '127.0.0.1', () => {
			const { port } = s.address();
			s.close(() => res(port));
		});
	});

const cores = [];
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
	const child = spawn(STASHD, ['serve', '--db', db, '--port', String(port), '--no-audio', '--no-youtube'], { env, stdio: ['ignore', 'ignore', 'pipe'] });
	let log = '';
	child.stderr.on('data', (b) => (log = (log + b).slice(-4000)));
	cores.push({ child, log: () => log });
	const base = `http://127.0.0.1:${port}`;
	for (let i = 0; i < 100; i++) {
		try {
			const r = await fetch(`${base}/api/account`);
			if (r.ok) {
				const v = await r.json();
				check(v.available === true, `accounts are off in the test core: ${J(v)}`);
				return { base, log: () => log };
			}
		} catch (e) {
			if (e.message?.startsWith('accounts are off')) throw e;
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
/** One run of the core's mirror, done. */
async function synced(c) {
	const v = ok(await core(c, 'POST', '/api/mirror/sync', {}), 'mirror sync');
	check(v.outcome === 'done', `the run ended ${v.outcome}: ${v.message ?? ''}`);
	return v;
}
const liked = async (c) => ok(await core(c, 'GET', '/api/liked?offset=0&limit=200'), 'liked').rows.map((r) => r.title).sort();
async function playlist(c, name) {
	const rows = ok(await core(c, 'GET', '/api/playlists'), 'playlists').rows;
	const p = rows.find((r) => r.name === name);
	if (!p) return null;
	return { id: p.id, items: ok(await core(c, 'GET', `/api/playlists/${p.id}/tracks?offset=0&limit=200`), 'tracks').rows.map((r) => r.title) };
}

function stopCores() {
	for (const c of cores) c.child.kill();
}
process.on('exit', stopCores);

// ---------------------------------------------------------------- the phone makes the account and mirrors first

console.log(`sync service at ${SYNC}\n`);
const P = await newDevice('phone', 'Ref Phone');
const p = { dks: {} };
const PL1 = `m_${alnum(16)}`;
let A;
let pc = {};

await step('phone', 'creates the account with the reference code (the vault, the key sealed to the account)', async () => {
	const kdf = { ...ref.KDF_DEFAULT, salt: ref.b64(ref.random(16)) };
	const pw = await ref.derivePassword(PW, kdf);
	p.account = await ref.newKeyPair();
	p.spaceId = `s_${ref.b64(ref.random(16))}`;
	p.k = ref.random(32);
	p.dks[1] = await ref.dataKey(p.k, p.spaceId);
	const proof = await ref.accountProof({ spaceId: p.spaceId, epoch: 1, k: ref.b64(p.k), members: [P.id], account: p.account });
	const envelope = await ref.sealKey({ spaceId: p.spaceId, epoch: 1, id: 'acct', pub: p.account.pub, doc: ref.stashKey(1, p.k, [P.id], proof) });
	const r = await call('POST', '/v1/account', {
		dev: P,
		body: {
			name: NAME,
			kdf,
			authKey: ref.b64(pw.authKey),
			vaultPw: await ref.sealVault(pw.wrapKey, p.account.pkcs8, NAME, 'pw'),
			pub: p.account.pub,
			record: { on: false, wording: '2026-11-28' },
			envelope,
			space: { create: { id: p.spaceId, device: { ...record(P), labelCt: await ref.seal(p.dks[1], p.spaceId, 1, `label:${P.id}`, ref.label(P, P.name)) } } }
		}
	});
	expectStatus(r, 201);
});

await step('phone', 'writes the mirror settings (every kind both ways, by the phone) and a batch: a like, a play, a playlist, joined', async () => {
	const config = {
		kind: 'stash-mirror-config', v: 1, at: [T, 0, P.id],
		likes: { dir: 'both', since: 0, by: P.id }, plays: { dir: 'both', since: 0, by: P.id },
		playlists: { dir: 'both', since: 0, by: P.id, ids: [PL1], newOnes: true }
	};
	wire.readConfig(config); // the web's reader takes it
	const put = await call('PUT', `/v1/spaces/${p.spaceId}/slots/config`, { dev: P, body: { env: await ref.seal(p.dks[1], p.spaceId, 1, 'config', config) } });
	expectStatus(put, 200);
	p.pl1 = { name: 'Phone list', items: [TEARDROP, ANGEL] };
	const ops = [
		{ t: 'like', s: TEARDROP, on: true, at: [T, 1, P.id] },
		{ t: 'play', s: TEARDROP, playedAt: T - 3_600_000 },
		{ t: 'pl', id: PL1, at: [T, 2, P.id], parent: null, name: p.pl1.name, items: p.pl1.items },
		{ t: 'joined', kind: 'likes', since: 0 },
		{ t: 'joined', kind: 'plays', since: 0 },
		{ t: 'joined', kind: 'playlists', since: 0 }
	];
	const doc = { kind: 'stash-mirror-ops', v: 1, device: P.id, ops };
	check(wire.readOps(doc).ops.length === ops.length, 'the web reads fewer ops than were written');
	const r = await call('POST', `/v1/spaces/${p.spaceId}/log`, { dev: P, body: { env: await ref.seal(p.dks[1], p.spaceId, 1, 'log', doc) } });
	expectStatus(r, 201);
	p.seen = r.body.seq;
	return `seq ${r.body.seq}`;
});

// ---------------------------------------------------------------- the computer signs in with a library of its own

await step('computer', 'a test core takes in a library file: one like, one play, one playlist of its own', async () => {
	A = await startCore('mirror-a');
	const file = {
		kind: 'stash-web-library', v: 1,
		likes: [{ item: WINDOWLICKER, likedAt: T - 86_400_000 }],
		playlists: [{ id: 'pc1', name: 'Computer list', items: [WINDOWLICKER, XTAL], createdAt: T - 86_400_000 }],
		history: [{ item: XTAL, playedAt: T - 7_200_000 }]
	};
	const r = await fetch(`${A.base}/api/import`, { method: 'POST', body: JSON.stringify(file) });
	check(r.status === 200, `import: HTTP ${r.status} ${await r.text()}`);
	check(J(await liked(A)) === J(['Windowlicker']), `liked ${J(await liked(A))}`);
	check(J((await playlist(A, 'Computer list'))?.items) === J(['Windowlicker', 'Xtal']), 'no Computer list');
});

await step('computer', 'signs in; the mirror asks the first-merge question (1 here, 1 there, none both) and takes no like yet', async () => {
	const v = ok(await core(A, 'POST', '/api/account/signin', { name: NAME, password: PW }), 'sign in');
	check(v.signedIn === true, J(v));
	const m = await synced(A);
	const q = m.question;
	check(q && q.here === 1 && q.there === 1 && q.both === 0 && q.combined === 2, `question ${J(q)}`);
	check(J(await liked(A)) === J(['Windowlicker']), `liked ${J(await liked(A))}`);
	pc.question = q;
	return `on: ${m.on}, joined ${J(m.joined)}`;
});

await step('computer', 'answers Combine: both likes; the phone’s playlist; the phone’s play in History “on Ref Phone”, not in its own', async () => {
	const q = pc.question;
	const v = ok(await core(A, 'POST', '/api/mirror/answer', { choice: 'combine', since: q.since, here: q.here, there: q.there, both: q.both }), 'answer');
	check(v.outcome === 'done' && v.question === null, J(v));
	check(J(await liked(A)) === J(['Teardrop', 'Windowlicker']), `liked ${J(await liked(A))}`);
	check(J((await playlist(A, 'Phone list'))?.items) === J(['Teardrop', 'Angel']), `Phone list ${J(await playlist(A, 'Phone list'))}`);
	const mirrored = ok(await core(A, 'GET', '/api/history/mirrored?offset=0&limit=50'), 'mirrored').rows;
	check(mirrored.length === 1 && mirrored[0].title === 'Teardrop' && mirrored[0].playedAtMs === T - 3_600_000 && mirrored[0].deviceName === 'Ref Phone', J(mirrored));
	const own = ok(await core(A, 'GET', '/api/history?offset=0&limit=50'), 'history').rows;
	check(own.length === 1 && own[0].title === 'Xtal', `own history ${J(own.map((r) => r.title))}`);
});

await step('phone', 'reads what the computer sent (the web’s reader): its like once, its play, its playlist, joined; nothing sent back', async () => {
	const entries = await readLog(P, p, p.seen);
	check(entries.length > 0, 'the computer sent nothing');
	const info = await call('GET', `/v1/spaces/${p.spaceId}`, { dev: P });
	pc.id = info.body.devices.find((d) => d.type === 'desktop').id;
	check(entries.every((e) => e.device === pc.id), J(entries.map((e) => e.device)));
	const ops = entries.flatMap((e) => e.ops);
	const likes = ops.filter((o) => o.t === 'like');
	check(likes.length === 1 && likes[0].on === true && likes[0].s.title === 'Windowlicker' && likes[0].at[2] === pc.id, `likes ${J(likes)}`);
	const plays = ops.filter((o) => o.t === 'play');
	check(plays.length === 1 && plays[0].s.title === 'Xtal' && plays[0].playedAt === T - 7_200_000, `plays ${J(plays)}`);
	const pls = ops.filter((o) => o.t === 'pl');
	check(pls.length === 1 && wire.MIRROR_ID.test(pls[0].id) && pls[0].id !== PL1 && pls[0].name === 'Computer list' && pls[0].parent === null, `playlists ${J(pls)}`);
	check(J(titles(pls[0].items)) === J(['Windowlicker', 'Xtal']), J(pls[0].items));
	const joined = ops.filter((o) => o.t === 'joined').map((o) => o.kind).sort();
	check(J(joined) === J(['likes', 'playlists', 'plays']), `joined ${J(joined)}`);
	pc.list = pls[0];
	p.seen = entries.at(-1).seq;
	return `${entries.length} batch(es), ${ops.length} ops`;
});

await step('phone', 'reads the settings the computer wrote: its playlist added to the ids, every kind still both ways, by the phone', async () => {
	const r = await call('GET', `/v1/spaces/${p.spaceId}/slots/config`, { dev: P });
	expectStatus(r, 200);
	const c = wire.readConfig(await ref.open(p.dks[1], p.spaceId, 'config', r.body.env));
	check(c.playlists.ids.includes(PL1) && c.playlists.ids.includes(pc.list.id), `ids ${J(c.playlists.ids)}`);
	check(c.likes.dir === 'both' && c.plays.dir === 'both' && c.playlists.dir === 'both' && c.playlists.newOnes === true, J(c));
	check(c.likes.by === P.id, `by ${c.likes.by}`);
	return `written by the ${r.body.device === pc.id ? 'computer' : 'phone'}`;
});

await step('computer', 'runs again 6 s and 11 s later (past the Worker’s 5 s idle close): each run done, nothing sent', async () => {
	const head = (await call('GET', `/v1/spaces/${p.spaceId}`, { dev: P })).body.head;
	for (const gap of [6_000, 11_000]) {
		await sleep(gap);
		await synced(A);
	}
	const after = (await call('GET', `/v1/spaces/${p.spaceId}`, { dev: P })).body.head;
	check(after === head, `head ${head} -> ${after}`);
	return `head ${head}`;
});

// ---------------------------------------------------------------- changes both ways

await step('phone', 'unlikes Teardrop, plays Angel, edits its playlist from the version it sent (the web’s hash as parent)', async () => {
	const parent = await playlistHash({ name: p.pl1.name, items: p.pl1.items });
	p.pl1 = { name: 'Phone list (edited)', items: [TEARDROP, UNFINISHED] };
	const t = Date.now();
	const ops = [
		{ t: 'like', s: TEARDROP, on: false, at: [t, 0, P.id] },
		{ t: 'play', s: ANGEL, playedAt: t - 60_000 },
		{ t: 'pl', id: PL1, at: [t, 1, P.id], parent, name: p.pl1.name, items: p.pl1.items }
	];
	const r = await call('POST', `/v1/spaces/${p.spaceId}/log`, { dev: P, body: { env: await ref.seal(p.dks[1], p.spaceId, 1, 'log', { kind: 'stash-mirror-ops', v: 1, device: P.id, ops }) } });
	expectStatus(r, 201);
	p.seen = r.body.seq;
});

await step('computer', 'takes them: Teardrop unliked, the playlist renamed with its new songs, two of the phone’s plays in History', async () => {
	await synced(A);
	check(J(await liked(A)) === J(['Windowlicker']), `liked ${J(await liked(A))}`);
	check((await playlist(A, 'Phone list')) === null, 'the old name is still there');
	check(J((await playlist(A, 'Phone list (edited)'))?.items) === J(['Teardrop', 'Unfinished Sympathy']), J(await playlist(A, 'Phone list (edited)')));
	const mirrored = ok(await core(A, 'GET', '/api/history/mirrored?offset=0&limit=50'), 'mirrored').rows;
	check(J(mirrored.map((r) => r.title)) === J(['Angel', 'Teardrop']), J(mirrored.map((r) => r.title)));
});

await step('computer', 'adds a song to the phone’s playlist: the phone reads it with the web’s hash of its own version as parent', async () => {
	const pl = await playlist(A, 'Phone list (edited)');
	const wl = ok(await core(A, 'GET', '/api/liked?offset=0&limit=200'), 'liked').rows.find((r) => r.title === 'Windowlicker');
	ok(await core(A, 'POST', `/api/playlists/${pl.id}/add`, { ids: [wl.id] }), 'add');
	await synced(A);
	const entries = await readLog(P, p, p.seen);
	const ops = entries.flatMap((e) => e.ops);
	const pls = ops.filter((o) => o.t === 'pl');
	check(pls.length === 1 && pls[0].id === PL1, `playlists ${J(pls)}`);
	check(pls[0].parent === (await playlistHash(p.pl1)), `parent ${pls[0].parent}, the web's hash ${await playlistHash(p.pl1)}`);
	check(pls[0].name === 'Phone list (edited)' && J(titles(pls[0].items)) === J(['Teardrop', 'Unfinished Sympathy', 'Windowlicker']), J(pls[0]));
	check(ops.every((o) => o.t === 'pl'), `more than the edit: ${J(ops.map((o) => o.t))}`);
	p.pl1 = { name: pls[0].name, items: pls[0].items };
	p.seen = entries.at(-1).seq;
});

await step('computer', 'deletes its playlist from the window: “every device”, gone here, and the phone reads the delete', async () => {
	const pl = await playlist(A, 'Computer list');
	const how = ok(await core(A, 'GET', `/api/mirror/removal/${pl.id}`), 'removal');
	check(how.how === 'allDevices' && how.send === true, J(how));
	ok(await core(A, 'POST', `/api/playlists/${pl.id}/delete`, {}), 'delete');
	check((await playlist(A, 'Computer list')) === null, 'still here');
	await synced(A);
	const entries = await readLog(P, p, p.seen);
	const pls = entries.flatMap((e) => e.ops).filter((o) => o.t === 'pl');
	check(pls.length === 1 && pls[0].id === pc.list.id && pls[0].items === null, `ops ${J(pls)}`);
	p.seen = entries.at(-1).seq;
});

await step('phone', 'deletes its playlist (items null): the computer removes it; the songs stay in its library', async () => {
	const t = Date.now();
	const parent = await playlistHash(p.pl1);
	const ops = [{ t: 'pl', id: PL1, at: [t, 0, P.id], parent, name: p.pl1.name, items: null }];
	const r = await call('POST', `/v1/spaces/${p.spaceId}/log`, { dev: P, body: { env: await ref.seal(p.dks[1], p.spaceId, 1, 'log', { kind: 'stash-mirror-ops', v: 1, device: P.id, ops }) } });
	expectStatus(r, 201);
	p.seen = r.body.seq;
	await synced(A);
	check((await playlist(A, 'Phone list (edited)')) === null, 'still on the computer');
	const songs = ok(await core(A, 'GET', '/api/tracks?offset=0&limit=200'), 'tracks').rows.map((r) => r.title);
	check(songs.includes('Unfinished Sympathy'), J(songs));
});

// ---------------------------------------------------------------- the computer rotates; its snapshot under the new key

const C = await newDevice('desktop', 'Ref Computer');
const c = { dks: {} };

await step('computer', 'signs the phone out: it rotates (epoch 2), and its next run writes the snapshot under the new key first', async () => {
	const v = ok(await core(A, 'POST', '/api/link/remove', { id: P.id }), 'remove');
	check(v.problem === null, `problem: ${v.problem}`);
	await synced(A);
});

await step('computer (ref)', 'signs in at epoch 2, reads the snapshot’s parts (the web’s readState): every like, tombstone, play, playlist', async () => {
	const s = await refSignIn(NAME, C, PW);
	check(s.epoch === 2, `epoch ${s.epoch}`);
	c.spaceId = s.login.spaceId;
	c.k = s.k;
	c.dks[2] = await ref.dataKey(s.k, c.spaceId);
	const labelCt = await ref.seal(c.dks[2], c.spaceId, 2, `label:${C.id}`, ref.label(C, C.name));
	expectStatus(await call('POST', `/v1/spaces/${c.spaceId}/join`, { dev: C, body: { ticket: s.login.ticket, labelCt } }), 201);
	const info = (await call('GET', `/v1/spaces/${c.spaceId}`, { dev: C })).body;
	check(info.epoch === 2 && !info.rotationDue && !info.compactDue, J({ e: info.epoch, r: info.rotationDue, c: info.compactDue }));
	const snap = info.snapshot;
	check(snap && snap.epoch === 2 && snap.parts >= 1, `snapshot ${J(snap)}`);
	const envs = [];
	for (let i = 0; i < snap.parts; i++) {
		const r = await call('GET', `/v1/spaces/${c.spaceId}/snapshot/${i}`, { dev: C });
		expectStatus(r, 200);
		check(r.body.uptoSeq === snap.uptoSeq && r.body.count === snap.parts, J(r.body));
		envs.push(r.body.env);
	}
	const st = wire.readState(await openSnapshot(c.dks[2], c.spaceId, snap.uptoSeq, envs));
	check(st.uptoSeq === snap.uptoSeq, `uptoSeq ${st.uptoSeq}`);
	const likes = Object.fromEntries(st.likes.map((l) => [l.s.title, l.on]));
	check(likes.Windowlicker === true && likes.Teardrop === false, `likes ${J(likes)}`);
	check(J(st.plays.map((x) => x.s.title).sort()) === J(['Angel', 'Teardrop', 'Xtal']), `plays ${J(st.plays.map((x) => x.s.title))}`);
	const pls = Object.fromEntries(st.playlists.map((x) => [x.id, x]));
	check(pls[PL1]?.items === null && pls[pc.list.id]?.items === null, `playlists ${J(st.playlists.map((x) => [x.id, x.items && titles(x.items)]))}`);
	check(await playlistHash({ name: 'x', items: null }) === pls[PL1].hash, `a deleted playlist's hash ${pls[PL1].hash}`);
	const mine = st.joined.filter((j) => j.device === pc.id).map((j) => j.kind).sort();
	check(J(mine) === J(['likes', 'playlists', 'plays']), `joined ${J(st.joined)}`);
	const log = await call('GET', `/v1/spaces/${c.spaceId}/log/after/${snap.uptoSeq}`, { dev: C });
	expectStatus(log, 200);
	check(log.body.entries.every((e) => e.env.e === 2), 'an old-key batch is still in the log');
	c.seen = log.body.head;
	return `${snap.parts} part(s) up to seq ${snap.uptoSeq}, ${st.likes.length} likes, ${st.plays.length} plays, ${st.playlists.length} playlists`;
});

await step('computer (ref)', 'likes Angel under the new key: the test core takes it', async () => {
	const ops = [{ t: 'like', s: ANGEL, on: true, at: [Date.now(), 0, C.id] }, { t: 'joined', kind: 'likes', since: 0 }];
	const r = await call('POST', `/v1/spaces/${c.spaceId}/log`, { dev: C, body: { env: await ref.seal(c.dks[2], c.spaceId, 2, 'log', { kind: 'stash-mirror-ops', v: 1, device: C.id, ops }) } });
	expectStatus(r, 201);
	ok(await core(A, 'POST', '/api/link/refresh', {}), 'link refresh');
	await synced(A);
	check(J(await liked(A)) === J(['Angel', 'Windowlicker']), `liked ${J(await liked(A))}`);
});

await step('computer', 'deletes the account: the mirror stops, the library keeps its likes and songs', async () => {
	const v = ok(await core(A, 'POST', '/api/account/delete', { password: PW }), 'delete');
	check(v.signedIn === false && v.linked === false, J(v));
	const m = ok(await core(A, 'GET', '/api/mirror'), 'mirror');
	check(m.on === false, J(m));
	check(J(await liked(A)) === J(['Angel', 'Windowlicker']), `liked ${J(await liked(A))}`);
});

stopCores();
console.log(failures ? `\n${failures} step(s) FAILED or skipped` : `\nall ${stepNo} steps passed`);
process.exit(failures ? 1 : 0);
