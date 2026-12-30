/**
 * What the account screens say, worked out from what the core told them (the web player's AccountFlow and YourStash words,
 * with "this computer" for "this browser"; PcFull / PcAccount, the picked mockups). Pure, so each state's words are tested
 * (words.test.ts) without drawing a screen.
 */
import type { LinkDevice } from '../core';
import { isAccountName, RESERVED_NAMES } from './names';
import type { MirrorView, Question, Removal } from './account-client';

export const TAKEN = 'That name is taken. Try another.';
export const TAKEN_MAYBE_MINE = 'That name is taken. If you just made this account, sign in with it.';
export const OFFLINE = 'Stash is set to work offline. Signing in needs the internet.';
export const REMOTE_SIGN_IN = 'To use a phone as the remote, sign in to your Stash on it.';

export const fmt = (n: number) => n.toLocaleString('en-US');

/** The line under the name field. `taken`: a name the server said is taken; `maybeMine`: one this computer may have made. */
export function nameSay(name: string, taken: string | null, maybeMine: string | null): { text: string; good: boolean; bad: boolean } {
	if (name.length < 3) return { text: '3 to 24 letters, numbers or _', good: false, bad: false };
	if (maybeMine === name) return { text: TAKEN_MAYBE_MINE, good: false, bad: true };
	if (RESERVED_NAMES.has(name) || taken === name) return { text: TAKEN, good: false, bad: true };
	if (!isAccountName(name)) return { text: '3 to 24 letters, numbers or _', good: false, bad: true };
	return { text: 'Looks good', good: true, bad: false };
}

/** This computer's likes that the account doesn't hold yet. */
export const extraOf = (q: Question) => Math.max(0, q.here - q.both);

/** The likes question's lead: "Your account has 1,284 liked songs. This computer has 212 that aren't in it yet." */
export function likesLead(q: Question): string {
	const extra = extraOf(q);
	return `Your account has ${fmt(q.there)} liked ${q.there === 1 ? 'song' : 'songs'}. This computer has ${fmt(extra)} that ${extra === 1 ? "isn't" : "aren't"} in it yet.`;
}
/** Under "Use my account's": what goes from here. */
export function accountsLikes(q: Question): string {
	const extra = extraOf(q);
	return `The ${fmt(extra)} extra ${extra === 1 ? 'is' : 'are'} unliked here.`;
}

/** The D17 confirm before a computer linked the old way signs in. */
export function moveWords(phoneName: string | null | undefined): string {
	return `Signing in moves this computer to your account's devices. Its link with ${phoneName || 'your phone'} ends. Nothing is deleted from this computer.`;
}

/** "all in sync", or what keeps it from being so (the link's problem first, then the likes question, the held unlikes, the mirror's problem). */
export function syncLine(o: { linkProblem?: string | null; mirror?: MirrorView | null }): string {
	const m = o.mirror;
	if (o.linkProblem) return o.linkProblem;
	if (m?.question) return 'waiting for your choice about likes';
	if (m?.heldRemovals) return 'waiting for your choice about unlikes';
	if (m?.problem) return m.problem;
	return 'all in sync';
}
/** "3 devices · all in sync"; the count is left out until the list has been read. */
export function statusLine(devices: readonly unknown[], line: string): string {
	return devices.length ? `${devices.length} ${devices.length === 1 ? 'device' : 'devices'} · ${line}` : line;
}

/** "today", "yesterday", "3 days ago", by calendar days in this computer's time zone. */
export function when(t: number, now = Date.now()): string {
	const day = (x: number) => Math.floor((x - new Date(x).getTimezoneOffset() * 60_000) / 86_400_000);
	const days = day(now) - day(t);
	return days <= 0 ? 'today' : days === 1 ? 'yesterday' : `${days} days ago`;
}
/** A device's line in Your Stash. */
export function deviceLine(d: Pick<LinkDevice, 'status' | 'me' | 'addedAt' | 'lastSeenAt'>, now = Date.now()): string {
	if (d.status === 'keyChanged') return 'Key changed: sign it out, then sign in there again';
	if (d.status === 'unverified') return 'Not verified yet';
	return d.me ? `Signed in ${when(d.addedAt, now)}` : `Used ${when(d.lastSeenAt, now)}`;
}

/** The 4-month line under Your Stash. */
export function fineLine(expiresAt: number | null | undefined): string {
	const base = 'Signing out never deletes anything from this computer. An account nobody opens for 4 months is deleted.';
	if (!expiresAt) return base;
	const until = new Date(expiresAt).toLocaleDateString('en-GB', { day: 'numeric', month: 'long', year: 'numeric' });
	return `${base} Yours is kept until ${until} at least, and every visit moves that on.`;
}

/** The held unlikes, as the phone asks about them ("Mirroring is holding … unlikes from this phone"). */
export function heldWords(n: number): string {
	return `Your Stash is holding ${fmt(n)} ${n === 1 ? 'unlike' : 'unlikes'} from this computer. Send ${n === 1 ? 'it' : 'them'} to your other devices, or keep ${n === 1 ? 'that like' : 'those likes'}?`;
}

/** What the playlist delete question says first (the web's `ui/playlist-removal.ts` words); null: nothing to add. */
export function removalLine(r: Removal | null, followed: boolean): string | null {
	if (!r || r.how === 'here') return null;
	if (r.how === 'notYet') return 'Your Stash is still catching up on this computer. Try again in a moment.';
	return followed ? 'Stops following it on every device signed in to your Stash.' : 'Deletes it on every device signed in to your Stash.';
}
/** What it adds while Stash can't tell the other devices: they hear of it later. `local`: Stash is set to the listener's own files
 * only (Settings › How Stash runs), which is offline for good. `reached` false: it is set to work online, and the network isn't there
 * (`askReached`). null: nothing to add. */
export function removalWait(r: Removal | null, o: { offline: boolean; local: boolean }, reached = true): string | null {
	if (r?.how !== 'allDevices' || !r.send) return null;
	if (!o.offline) return reached ? null : 'Stash can’t reach your other devices right now, so they keep it until it’s back online.';
	return o.local ? 'Stash is set to My own music files, so your other devices keep it until you change that.' : 'Stash is offline, so your other devices keep it until it’s back online.';
}

/** History: the device a play came from, as its row says it ("on Studio Laptop"). A computer's own name starts "Stash on …",
 *  which would read "on Stash on …". */
export const playedOn = (device: string) => device.replace(/^Stash on\s+/i, '').trim() || device;
