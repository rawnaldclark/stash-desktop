#!/usr/bin/env node
/**
 * Stash accounts on this computer against the reference implementation (MP3APK infra/sync-worker
 * `scripts/account-crypto.mjs`, the plain-JavaScript code every client is built from), both ways, on a real sync service run
 * locally (never the deployed one). The account part only (desktop plan 2026-11-29 §5; the mirror comes later):
 *
 *   a "phone" played by the reference creates the account; a test core signs in with only the name and the password, joins,
 *   seals a label the reference opens, signs the phone out and rotates with its own account envelope, whose proof a
 *   "computer" played by the reference checks with the reference's check; the core changes the password and the reference
 *   opens the vault it sealed; the core deletes the account.
 *
 *   a second test core creates an account; the reference signs in to it (the core's vault and PKCS#8, its envelope and proof),
 *   with the recovery code the core registered too; the core signs out everywhere and the reference, with the new password,
 *   opens the core's rotation sealed to the new account key; the core deletes the account.
 *
 *   wrangler dev --ip 127.0.0.1 --port 8796 --var PLAYER_KEY:dev-key --var ACCOUNT_SALT_KEY:dev-salt-key --persist-to <fresh>
 *   REF=<…/infra/sync-worker/scripts/account-crypto.mjs> STASHD=<…/stashd(.exe)> SCRATCH=<a scratch folder> \
 *     node scripts/accounts-reference.e2e.mjs
 *
 * Each test core runs on a scratch library of its own (its downloads folder set to a scratch folder before its first start),
 * with STASH_ACCOUNTS=1, STASH_NO_PHONE=1 and STASH_SYNC_URL=SYNC, on a free port, and is stopped at the end. The Worker allows
 * 20 account calls a minute and 10 sign-ups a day per network: the two halves are a minute apart. Needs Node 24 (the reference
 * uses Node's own Argon2id; the scratch libraries are prepared with node:sqlite). PASS or FAIL per step, exit 1 on any FAIL.
 */
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdirSync, rmSync } from 'node:fs';
import { createServer } from 'node:net';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { pathToFileURL } from 'node:url';

const REF = process.env.REF;
const STASHD = process.env.STASHD;
const SCRATCH = process.env.SCRATCH;
if (!REF || !STASHD || !SCRATCH) {
	console.error('Set REF (account-crypto.mjs), STASHD (the stashd binary) and SCRATCH (a scratch folder)');
	process.exit(2);
}
const SYNC = (process.env.SYNC ?? 'http://127.0.0.1:8796').replace(/\/$/, '');
if (/stashfm\.app/.test(SYNC)) {
	console.error('Never the deployed sync service: run the Worker locally');
	process.exit(2);
}
const ref = await import(pathToFileURL(REF).href);

const PW1 = 'violet tram seven kettle';
const PW2 = 'nine quiet copper lanterns';
const ALNUM = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789';
const alnum = (n) => Array.from(ref.random(n), (b) => ALNUM[b % ALNUM.length]).join('');
const nameOf = (tag) => `${tag}_${Math.random().toString(36).slice(2, 10)}`;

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
		console.log(`FAIL ${head}\n       ${String(e?.message ?? e).split('\n').slice(0, 6).join('\n       ')}`);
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

// ---------------------------------------------------------------- the reference's devices (they call the service directly)

async function newDevice(type, label) {
	const token = ref.random(32);
	return { type, name: label, id: `d_${alnum(16)}`, token: ref.b64(token), tokenHash: createHash('sha256').update(token).digest('base64url'), ...(await ref.newKeyPair()) };
}
const record = (d) => ({ id: d.id, type: d.type, pub: d.pub, tokenHash: d.tokenHash });
async function call(method, path, { body, dev, space } = {}) {
	const headers = {};
	if (dev) headers.Authorization = `Stash-Device ${dev.id}:${dev.token}`;
	if (space) headers['X-Stash-Space'] = space;
	if (body !== undefined) headers['content-type'] = 'application/json';
	const res = await fetch(SYNC + path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
	const text = await res.text();
	return { status: res.status, body: text ? JSON.parse(text) : null };
}
const expectStatus = (r, status) => check(r.status === status, `HTTP ${r.status}, wanted ${status}: ${JSON.stringify(r.body)}`);

/** The reference's own sign-in check (account-peer.mjs `openSignIn`): the vault, the public key, the envelope and its proof. */
async function refSignIn(name, dev, secret) {
	const start = await call('POST', '/v1/account/start', { body: { name } });
	expectStatus(start, 200);
	let proof;
	let wrap;
	let which;
	if (secret.code) {
		const rc = await ref.deriveRecovery(secret.code, start.body.kdf.salt);
		[proof, wrap, which] = [{ recAuth: ref.b64(rc.recAuth) }, rc.recWrap, 'rc'];
	} else {
		const pw = await ref.derivePassword(secret.password, start.body.kdf);
		[proof, wrap, which] = [{ authKey: ref.b64(pw.authKey) }, pw.wrapKey, 'pw'];
	}
	const r = await call('POST', '/v1/account/login', { body: { name, ...proof, device: record(dev) } });
	expectStatus(r, 200);
	const account = await ref.keyPairFromPkcs8(await ref.openVault(wrap, r.body.vault, name, which));
	check(account.pub === r.body.pub, "the vault's key is not the account's public key");
	const doc = await ref.openKey({ spaceId: r.body.spaceId, id: 'acct', privateKey: account.privateKey, pub: account.pub, env: r.body.envelope });
	check(doc.epoch === r.body.epoch, 'the envelope is of another epoch');
	const p = await ref.accountProof({ spaceId: r.body.spaceId, epoch: doc.epoch, k: doc.k, members: doc.members, account });
	check(p === doc.proof, "the account envelope's proof does not verify with the reference's check");
	return { login: r.body, account, k: ref.unb64(doc.k), members: doc.members };
}

async function joinSpace(dev, s) {
	const dk = await ref.dataKey(s.k, s.login.spaceId);
	const labelCt = await ref.seal(dk, s.login.spaceId, s.login.epoch, `label:${dev.id}`, ref.label(dev, dev.name));
	expectStatus(await call('POST', `/v1/spaces/${s.login.spaceId}/join`, { dev, body: { ticket: s.login.ticket, labelCt } }), 201);
	return dk;
}

/** The computer's label as the space lists it, opened by a member with the data key: it must be a desktop's, with its own key. */
async function computerLabel(dev, spaceId, dk) {
	const info = await call('GET', `/v1/spaces/${spaceId}`, { dev });
	expectStatus(info, 200);
	const pc = info.body.devices.find((d) => d.type === 'desktop' && d.id !== dev.id);
	check(pc, `no computer in the space: ${JSON.stringify(info.body.devices.map((d) => d.type))}`);
	const label = await ref.open(dk, spaceId, `label:${pc.id}`, pc.labelCt);
	check(label.kind === 'stash-label' && label.deviceId === pc.id && label.pub === pc.pub && label.type === 'desktop', JSON.stringify(label));
	return { pc, label, info: info.body };
}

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
	// The library made, and its downloads folder pointed at a scratch folder, before the core first starts.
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
				check(v.available === true, `accounts are off in the test core: ${JSON.stringify(v)}`);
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
	check(r.status === 200, `${what}: HTTP ${r.status} ${JSON.stringify(r.body)}`);
	return r.body;
};

function stopCores() {
	for (const c of cores) c.child.kill();
}
process.on('exit', stopCores);

// ---------------------------------------------------------------- 1: the reference makes the account, the computer signs in

console.log(`sync service at ${SYNC}\n`);
const name1 = nameOf('ref');
const P = await newDevice('phone', 'Ref Phone');
const p = {};
let A;

await step('phone', 'creates the account with the reference code (Argon2id 64 MiB, the vault, the key sealed to the account)', async () => {
	p.kdf = { ...ref.KDF_DEFAULT, salt: ref.b64(ref.random(16)) };
	const pw = await ref.derivePassword(PW1, p.kdf);
	p.account = await ref.newKeyPair();
	p.spaceId = `s_${ref.b64(ref.random(16))}`;
	p.k = ref.random(32);
	p.dk = await ref.dataKey(p.k, p.spaceId);
	const proof = await ref.accountProof({ spaceId: p.spaceId, epoch: 1, k: ref.b64(p.k), members: [P.id], account: p.account });
	const envelope = await ref.sealKey({ spaceId: p.spaceId, epoch: 1, id: 'acct', pub: p.account.pub, doc: ref.stashKey(1, p.k, [P.id], proof) });
	const r = await call('POST', '/v1/account', {
		dev: P,
		body: {
			name: name1,
			kdf: p.kdf,
			authKey: ref.b64(pw.authKey),
			vaultPw: await ref.sealVault(pw.wrapKey, p.account.pkcs8, name1, 'pw'),
			pub: p.account.pub,
			record: { on: false, wording: '2026-11-28' },
			envelope,
			space: { create: { id: p.spaceId, device: { ...record(P), labelCt: await ref.seal(p.dk, p.spaceId, 1, `label:${P.id}`, ref.label(P, P.name)) } } }
		}
	});
	expectStatus(r, 201);
});

await step('computer', 'a test core starts on a scratch library, accounts on, not signed in', async () => {
	A = await startCore('core-a');
	const v = ok(await core(A, 'GET', '/api/account'), 'the account view');
	check(v.signedIn === false, JSON.stringify(v));
});

await step('computer', 'signs in with the name and the password only: it opens the reference’s vault and checks its envelope', async () => {
	const v = ok(await core(A, 'POST', '/api/account/signin', { name: name1, password: PW1 }), 'sign in');
	check(v.signedIn === true && v.name === name1 && v.record?.on === false, JSON.stringify(v));
});

await step('phone', 'sees the computer in the space and opens the label it sealed under the space key', async () => {
	const { label } = await computerLabel(P, p.spaceId, p.dk);
	return `a desktop's label with its own key, a name of ${label.name.length} characters`;
});

await step('computer', 'lists the phone, its label opened and its key pinned', async () => {
	const v = ok(await core(A, 'POST', '/api/link/refresh', {}), 'link refresh');
	const phone = v.devices.find((d) => d.kind === 'phone' || d.type === 'phone');
	check(phone && phone.name === 'Ref Phone' && phone.status === 'ok', JSON.stringify(v.devices));
	check(v.inAccount === true && v.problem === null, JSON.stringify(v));
});

await step('computer', 'signs the phone out: it is cut off, and the computer rotates with its own account envelope', async () => {
	const v = ok(await core(A, 'POST', '/api/link/remove', { id: P.id }), 'remove');
	check(v.problem === null, `problem: ${v.problem}`);
	expectStatus(await call('GET', `/v1/spaces/${p.spaceId}`, { dev: P }), 401);
});

await step('computer (ref)', 'signs in after the computer’s rotation: the computer’s envelope opens and its proof passes the reference’s check', async () => {
	const C = await newDevice('desktop', 'Ref Computer');
	const s = await refSignIn(name1, C, { password: PW1 });
	check(s.login.epoch === 2, `epoch ${s.login.epoch}, wanted 2`);
	check(s.account.pub === p.account.pub, 'another account key');
	check(s.members.length === 1, `members ${JSON.stringify(s.members)}`);
	const dk = await joinSpace(C, s);
	const { info } = await computerLabel(C, s.login.spaceId, dk);
	check(info.epoch === 2 && info.rotationDue === false, JSON.stringify({ epoch: info.epoch, due: info.rotationDue }));
	return 'the computer’s label sealed again under epoch 2 opens too';
});

await step('computer', 'changes the password; the reference opens the vault it sealed, and the old password is refused', async () => {
	ok(await core(A, 'POST', '/api/account/password', { password: PW2 }), 'new password');
	const D = await newDevice('desktop', 'Ref Computer 2');
	const s = await refSignIn(name1, D, { password: PW2 });
	check(s.account.pub === p.account.pub, 'the new vault holds another key');
	const start = await call('POST', '/v1/account/start', { body: { name: name1 } });
	const old = await ref.derivePassword(PW1, start.body.kdf);
	expectStatus(await call('POST', '/v1/account/login', { body: { name: name1, authKey: ref.b64(old.authKey), device: record(D) } }), 401);
	const v = ok(await core(A, 'POST', '/api/account/refresh', {}), 'refresh');
	check(v.passwordChanged === false, 'its own change was said as another device’s');
});

await step('computer', 'deletes the account; nothing says it was signed out elsewhere', async () => {
	const v = ok(await core(A, 'POST', '/api/account/delete', { password: PW2 }), 'delete');
	check(v.signedIn === false && v.linked === false, JSON.stringify(v));
	const link = ok(await core(A, 'GET', '/api/link'), 'link');
	check(link.notice === null, `notice: ${link.notice}`);
	const start = await call('POST', '/v1/account/start', { body: { name: name1 } });
	const pw = await ref.derivePassword(PW2, start.body.kdf);
	const D = await newDevice('desktop', 'Ref Computer 3');
	expectStatus(await call('POST', '/v1/account/login', { body: { name: name1, authKey: ref.b64(pw.authKey), device: record(D) } }), 401);
});

// ---------------------------------------------------------------- 2: the computer makes the account, the reference signs in

if (!stop) {
	console.log('\n(a minute for the Worker’s account limits)\n');
	await sleep(61_000);
}
const name2 = nameOf('pc');
let B;
const Q = await newDevice('phone', 'Ref Phone 2');
const q = {};

await step('computer', 'a second test core creates an account (a new space, the listening choice, no recovery code yet)', async () => {
	B = await startCore('core-b');
	const v = ok(await core(B, 'POST', '/api/account/create', { name: name2, password: PW1, share: true }), 'create');
	check(v.signedIn === true && v.recovery === false && v.record?.on === true, JSON.stringify(v));
});

await step('phone (ref)', 'signs in: the computer’s vault (its PKCS#8 as WebCrypto reads it) and its envelope and proof', async () => {
	const s = await refSignIn(name2, Q, { password: PW1 });
	check(s.login.epoch === 1 && s.login.recovery === false && s.login.record?.on === true, JSON.stringify({ e: s.login.epoch, r: s.login.recovery, rec: s.login.record }));
	q.s = s;
	q.dk = await joinSpace(Q, s);
	const { label } = await computerLabel(Q, s.login.spaceId, q.dk);
	q.spaceId = s.login.spaceId;
	return `a desktop's label with its own key, a name of ${label.name.length} characters`;
});

await step('computer', 'lists the phone that signed in', async () => {
	const v = ok(await core(B, 'POST', '/api/link/refresh', {}), 'link refresh');
	const phone = v.devices.find((d) => d.type === 'phone');
	check(phone && phone.name === 'Ref Phone 2' && phone.status === 'ok', JSON.stringify(v.devices));
});

await step('computer', 'registers a recovery code; the reference signs in with it and opens the code’s vault', async () => {
	const code = ok(await core(B, 'POST', '/api/account/recovery/new', {}), 'new code').code;
	const v = ok(await core(B, 'POST', '/api/account/recovery/save', {}), 'save code');
	check(v.recovery === true, JSON.stringify(v));
	const R = await newDevice('desktop', 'Ref Computer 4');
	const s = await refSignIn(name2, R, { code: code.replaceAll('-', '') });
	check(s.account.pub === q.s.account.pub, 'the code’s vault holds another key');
	q.code = code;
});

await step('computer', 'signs out everywhere: the phone is cut off, and the reference with the new password opens the computer’s rotation', async () => {
	const v = ok(await core(B, 'POST', '/api/account/everywhere', { password: PW2 }), 'everywhere');
	check(v.hadCode === true && v.recovery === false && v.unfinished === false, JSON.stringify(v));
	expectStatus(await call('GET', `/v1/spaces/${q.spaceId}`, { dev: Q }), 401);
	const S = await newDevice('phone', 'Ref Phone 3');
	const s = await refSignIn(name2, S, { password: PW2 });
	check(s.login.epoch === 2, `epoch ${s.login.epoch}, wanted 2 (the computer’s rotation)`);
	check(s.account.pub !== q.s.account.pub, 'the account key did not change');
	const start = await call('POST', '/v1/account/start', { body: { name: name2 } });
	const rc = await ref.deriveRecovery(q.code.replaceAll('-', ''), start.body.kdf.salt);
	expectStatus(await call('POST', '/v1/account/login', { body: { name: name2, recAuth: ref.b64(rc.recAuth), device: record(S) } }), 401);
	return 'the old code no longer opens it';
});

await step('computer', 'deletes the account', async () => {
	const v = ok(await core(B, 'POST', '/api/account/delete', { password: PW2 }), 'delete');
	check(v.signedIn === false && v.linked === false, JSON.stringify(v));
});

stopCores();
console.log(failures ? `\n${failures} step(s) FAILED or skipped` : `\nall ${stepNo} steps passed`);
process.exit(failures ? 1 : 0);
