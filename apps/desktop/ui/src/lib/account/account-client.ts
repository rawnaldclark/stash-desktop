/**
 * Stash accounts as the window reaches them: a thin client over the core's local routes (`/api/account/*`, the account's part
 * of `/api/link/*` and `/api/mirror/*`; desktop plan 2026-11-29 §4). The method names are the web player's `AccountService`'s
 * (`create`, `signIn`, `makeRecoveryCode`, `saveRecovery`, `setPassword`, `discardDraft`, `view`…), so the screens ported from
 * it change little.
 *
 * Nothing secret is kept here. A password crosses once, in the body of the one request that needs it, and is not stored; a
 * new recovery code comes back once to be shown, and the core keeps it until "I've saved it". Every key, every call to the
 * sync service and every merge is the core's.
 */
import { at } from '../core';
import type { LinkView } from '../core';

/** What the core says of the account on this computer (`GET /api/account`). */
export type AccountView = {
	/** This build has Stash accounts. Without, nothing else is said. */
	available: boolean;
	/** Stash is set to work offline: account actions answer that they need the internet. */
	offline?: boolean;
	busy?: boolean;
	signedIn?: boolean;
	/** The Stash name: for the account page and the sign-in only, never anywhere else. */
	name?: string | null;
	record?: { on: boolean; wording: string } | null;
	/** The account has a recovery code. */
	recovery?: boolean;
	/** Kept until this time at least (ms); every visit moves it on. */
	expiresAt?: number | null;
	/** Signed in with the recovery code: a new password comes before anything else. */
	mustSetPassword?: boolean;
	/** "Password changed on another device", until dismissed. */
	passwordChanged?: boolean;
	/** The account has a key this computer doesn't hold: sign in again. */
	stale?: boolean;
	/** A "Sign out everywhere" whose answer never came. */
	unfinished?: boolean;
	linked?: boolean;
	/** Linked to a phone the old way (a space with no account): signing in ends that link (D17). */
	linkedOldWay?: boolean;
	phoneName?: string | null;
	/** In an account's space by a phone's code, not signed in here: the account's name, to sign in to finish. */
	spaceAccount?: string | null;
	codeShown?: boolean;
};

/** The first merge's question about likes, when both sides hold likes the other lacks. */
export type Question = { kind: 'likes'; oneWay: boolean; here: number; there: number; both: number; combined: number; since: number; changedSinceAnswer: boolean };

/** How the mirror is doing (`GET /api/mirror`), and what a run that was asked for came to. */
export type MirrorView = {
	/** The mirror runs here: an account's space. */
	on: boolean;
	busy: boolean;
	/** Why the last run didn't finish, in the listener's words. */
	problem: string | null;
	syncedAt: number;
	question: Question | null;
	/** Waiting for the device that turned likes on to join before the first merge of likes. */
	waiting: boolean;
	joined: string[];
	/** Unlikes from this computer held back (a run that would remove a big part of the likes): send them, or keep the likes. */
	heldRemovals: number;
	mirrored?: number;
	outcome?: 'done' | 'noAccount' | 'retry' | 'signedOut' | 'failed';
	message?: string;
};

/** What deleting a playlist does here (`GET /api/mirror/removal/{id}`). */
export type Removal = { how: 'here' } | { how: 'allDevices'; send: boolean } | { how: 'notYet'; message: string };

/** The likes answer: keep both, the account's, or this computer's. */
export type Choice = 'combine' | 'theirs' | 'mine';

/** A refusal, in the listener's words, with the core's code ("taken", "denied", "wait"…). */
export class AccountError extends Error {
	readonly code: string;
	/** A taken name that may be the listener's own account (its sign-up's answer was lost). */
	readonly maybeMine: boolean;
	/** How long to wait before trying again, in seconds. */
	readonly retryAfter?: number;
	constructor(code: string, message: string, o: { maybeMine?: boolean; retryAfter?: number } = {}) {
		super(message);
		this.name = 'AccountError';
		this.code = code;
		this.maybeMine = !!o.maybeMine;
		this.retryAfter = o.retryAfter;
	}
}

const NOT_ANSWERING = 'The Stash core is not answering.';

async function call<T>(method: 'GET' | 'POST', path: string, body?: unknown): Promise<T> {
	let response: Response;
	try {
		response = await fetch(at(path), method === 'GET' ? undefined : { method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body ?? {}) });
	} catch {
		throw new AccountError('core', NOT_ANSWERING);
	}
	const json = (await response.json().catch(() => null)) as Record<string, unknown> | null;
	if (response.ok && json) return json as T;
	const e = (json?.error ?? {}) as { code?: string; message?: string };
	const code = typeof json?.code === 'string' ? json.code : (e.code ?? 'failed');
	const message = typeof json?.message === 'string' ? json.message : (e.message ?? (response.ok ? NOT_ANSWERING : 'Something went wrong. Try again.'));
	throw new AccountError(code, message, { maybeMine: json?.maybeMine === true, retryAfter: typeof json?.retryAfter === 'number' ? json.retryAfter : undefined });
}

// ------------------------------------------------------------------------------------------------ the account

export const view = () => call<AccountView>('GET', '/api/account');
/** Makes the account: the name, the password, the listening choice. No recovery code yet. */
export const create = (o: { name: string; password: string; share: boolean }) => call<AccountView>('POST', '/api/account/create', o);
/** The listener left the sign-up: what the password made is wiped in the core. */
export const discardDraft = () => void call('POST', '/api/account/discard').catch(() => {});
/** A new recovery code to show (six groups of four). Nothing is registered until `saveRecovery`. */
export const makeRecoveryCode = async () => (await call<AccountView & { code: string }>('POST', '/api/account/recovery/new')).code;
/** Registers the code on screen as the account's ("I've saved it"); the old one, if any, stops working. */
export const saveRecovery = () => call<AccountView>('POST', '/api/account/recovery/save');
/** Saves the code on screen as a text file, where the listener picks with the system's save dialog. False: not saved. */
export const saveCodeFile = async () => (await call<AccountView & { saved: boolean }>('POST', '/api/account/recovery/file')).saved;
/** Signs in with the Stash name and the password, or the recovery code (a new password is asked for next). */
export const signIn = (o: { name: string; password: string } | { name: string; code: string }) => call<AccountView>('POST', '/api/account/signin', o);
export const setPassword = (password: string) => call<AccountView>('POST', '/api/account/password', { password });
/** "Share my listening". */
export const setRecord = (on: boolean) => call<AccountView>('POST', '/api/account/record', { on });
/** Signs every other device out, with a new password. `hadCode`: the account had a recovery code, which no longer works. */
export const signOutEverywhere = (password: string) => call<AccountView & { hadCode: boolean }>('POST', '/api/account/everywhere', { password });
export const deleteAccount = (password: string) => call<AccountView>('POST', '/api/account/delete', { password });
/** Signs out of this computer; its library stays. */
export const signOut = () => call<AccountView>('POST', '/api/account/signout');
/** Asks the account again (a password changed on another device, the 4-month line). */
export const refresh = () => call<AccountView>('POST', '/api/account/refresh');
export const dismissPasswordChanged = () => call<AccountView>('POST', '/api/account/password-changed/seen');

// ------------------------------------------------------------------------------------------------ this computer's devices

/** Renames this computer: the name the other devices see. */
export const rename = (name: string) => call<LinkView>('POST', '/api/link/rename', { name });
/** Signs another device out. */
export const removeDevice = (id: string) => call<LinkView>('POST', '/api/link/remove', { id });
/** "You were signed out of your Stash on this computer." was seen. */
export const dismissNotice = () => call<LinkView>('POST', '/api/link/notice/seen');

// ------------------------------------------------------------------------------------------------ the mirror

export const mirror = () => call<MirrorView>('GET', '/api/mirror');
/** A run now, answered when it ends (the first merge after a sign-in, and its question). */
export const sync = () => call<MirrorView>('POST', '/api/mirror/sync');
/** The window came to the front: a run at most every 30 s, answered at once with how the mirror is. */
export const front = () => call<MirrorView>('POST', '/api/mirror/sync', { front: true });
/** The likes answer, bound to the counts the question showed. */
export const answer = (choice: Choice, q: Question) =>
	call<MirrorView>('POST', '/api/mirror/answer', { choice, since: q.since, here: q.here, there: q.there, both: q.both });
/** The unlikes held back: send them (`true`), or keep those likes (`false`). */
export const release = (send: boolean) => call<MirrorView>('POST', '/api/mirror/release', { send });
/** What deleting the playlist `id` does here. */
export const removal = (id: string | number) => call<Removal>('GET', `/api/mirror/removal/${encodeURIComponent(String(id))}`);
/** Whether the account's other devices can be told now: asked of the service itself, so it takes a moment (three seconds at most). */
export const reached = async (): Promise<boolean> => (await call<{ reached: boolean }>('GET', '/api/mirror/reach')).reached;
