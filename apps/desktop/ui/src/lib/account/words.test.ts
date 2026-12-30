import { describe, expect, it } from 'vitest';
import type { MirrorView, Question } from './account-client';
import { accountsLikes, deviceLine, fineLine, heldWords, likesLead, moveWords, nameSay, playedOn, removalLine, removalWait, statusLine, syncLine, TAKEN, TAKEN_MAYBE_MINE, when } from './words';

const q = (o: Partial<Question> = {}): Question => ({ kind: 'likes', oneWay: false, here: 230, there: 1284, both: 18, combined: 1496, since: 812, changedSinceAnswer: false, ...o });
const mirror = (o: Partial<MirrorView> = {}): MirrorView => ({ on: true, busy: false, problem: null, syncedAt: 0, question: null, waiting: false, joined: [], heldRemovals: 0, ...o });

describe('the name step', () => {
	it('asks for 3 to 24, says a reserved or taken name is taken, and a lost sign-up’s may be the listener’s own', () => {
		expect(nameSay('ab', null, null)).toEqual({ text: '3 to 24 letters, numbers or _', good: false, bad: false });
		expect(nameSay('stash', null, null)).toEqual({ text: TAKEN, good: false, bad: true });
		expect(nameSay('listener_one', 'listener_one', null).text).toBe(TAKEN);
		expect(nameSay('listener_one', 'listener_one', 'listener_one').text).toBe(TAKEN_MAYBE_MINE);
		// D19: another name after a taken one is fine again.
		expect(nameSay('listener_two', 'listener_one', 'listener_one')).toEqual({ text: 'Looks good', good: true, bad: false });
	});
});

describe('the likes question', () => {
	it('counts this computer’s extra likes in the PC mockup’s words', () => {
		expect(likesLead(q())).toBe("Your account has 1,284 liked songs. This computer has 212 that aren't in it yet.");
		expect(likesLead(q({ there: 1, here: 2, both: 1 }))).toBe("Your account has 1 liked song. This computer has 1 that isn't in it yet.");
		expect(accountsLikes(q())).toBe('The 212 extra are unliked here.');
		expect(accountsLikes(q({ here: 19 }))).toBe('The 1 extra is unliked here.');
	});
});

describe('the D17 confirm', () => {
	it('names the phone whose link ends', () => {
		expect(moveWords('Pixel 6')).toBe("Signing in moves this computer to your account's devices. Its link with Pixel 6 ends. Nothing is deleted from this computer.");
		expect(moveWords(null)).toContain('Its link with your phone ends.');
	});
});

describe('the account card', () => {
	it('says all in sync, or what keeps it from being so', () => {
		expect(statusLine([1, 2, 3], syncLine({ mirror: mirror() }))).toBe('3 devices · all in sync');
		expect(statusLine([1], syncLine({ mirror: mirror() }))).toBe('1 device · all in sync');
		expect(statusLine([], 'all in sync')).toBe('all in sync');
		expect(syncLine({ mirror: mirror({ question: q() }) })).toBe('waiting for your choice about likes');
		expect(syncLine({ mirror: mirror({ heldRemovals: 240 }) })).toBe('waiting for your choice about unlikes');
		expect(syncLine({ mirror: mirror({ problem: 'Can’t reach Stash right now.' }) })).toBe('Can’t reach Stash right now.');
		expect(syncLine({ linkProblem: 'Finishing the link. This takes a moment.', mirror: mirror({ question: q() }) })).toBe('Finishing the link. This takes a moment.');
	});

	it('says when each device was last used, by calendar day', () => {
		const now = new Date(2026, 10, 29, 9, 0).getTime();
		expect(when(new Date(2026, 10, 29, 0, 5).getTime(), now)).toBe('today');
		expect(when(new Date(2026, 10, 28, 23, 55).getTime(), now)).toBe('yesterday');
		expect(when(new Date(2026, 10, 26, 12, 0).getTime(), now)).toBe('3 days ago');
		const d = { status: 'ok' as const, me: false, addedAt: now, lastSeenAt: now };
		expect(deviceLine(d, now)).toBe('Used today');
		expect(deviceLine({ ...d, me: true }, now)).toBe('Signed in today');
		expect(deviceLine({ ...d, status: 'keyChanged' }, now)).toBe('Key changed: sign it out, then sign in there again');
		expect(deviceLine({ ...d, status: 'unverified' }, now)).toBe('Not verified yet');
	});

	it('keeps the 4-month line, with the date the account is kept until', () => {
		expect(fineLine(null)).toBe('Signing out never deletes anything from this computer. An account nobody opens for 4 months is deleted.');
		expect(fineLine(Date.UTC(2027, 2, 29, 12))).toBe(
			'Signing out never deletes anything from this computer. An account nobody opens for 4 months is deleted. Yours is kept until 29 March 2027 at least, and every visit moves that on.'
		);
	});

	it('asks about held unlikes as the phone does', () => {
		expect(heldWords(240)).toBe('Your Stash is holding 240 unlikes from this computer. Send them to your other devices, or keep those likes?');
		expect(heldWords(1)).toBe('Your Stash is holding 1 unlike from this computer. Send it to your other devices, or keep that like?');
	});
});

describe('a playlist delete', () => {
	it('says every device in an account’s space, and waits while catching up', () => {
		expect(removalLine({ how: 'here' }, false)).toBeNull();
		expect(removalLine(null, false)).toBeNull();
		expect(removalLine({ how: 'allDevices', send: true }, false)).toBe('Deletes it on every device signed in to your Stash.');
		expect(removalLine({ how: 'allDevices', send: false }, true)).toBe('Stops following it on every device signed in to your Stash.');
		expect(removalLine({ how: 'notYet', message: 'x' }, false)).toBe('Your Stash is still catching up on this computer. Try again in a moment.');
	});
	it('says when the other devices hear of it later', () => {
		const all = { how: 'allDevices', send: true } as const;
		expect(removalWait(all, { offline: false, local: false })).toBeNull();
		expect(removalWait(all, { offline: true, local: false })).toBe('Stash is offline, so your other devices keep it until it’s back online.');
		expect(removalWait(all, { offline: true, local: true })).toBe('Stash is set to My own music files, so your other devices keep it until you change that.');
		// Nowhere else yet, only here, or not deleted at all: nothing waits.
		expect(removalWait({ how: 'allDevices', send: false }, { offline: true, local: true })).toBeNull();
		expect(removalWait({ how: 'here' }, { offline: true, local: true })).toBeNull();
		expect(removalWait({ how: 'notYet', message: 'x' }, { offline: true, local: false })).toBeNull();
		expect(removalWait(null, { offline: true, local: false })).toBeNull();
		// Set to work online, but the network isn't there.
		const online = { offline: false, local: false };
		expect(removalWait(all, online, false)).toBe('Stash can’t reach your other devices right now, so they keep it until it’s back online.');
		expect(removalWait(all, online, true)).toBeNull();
		expect(removalWait({ how: 'allDevices', send: false }, online, false)).toBeNull();
		expect(removalWait({ how: 'here' }, online, false)).toBeNull();
		expect(removalWait(all, { offline: true, local: true }, false)).toBe('Stash is set to My own music files, so your other devices keep it until you change that.');
	});
});

describe('History', () => {
	it('says the device a play came from without a computer’s own "Stash on"', () => {
		expect(playedOn('Stash on Studio Laptop')).toBe('Studio Laptop');
		expect(playedOn('Pixel 6')).toBe('Pixel 6');
		expect(playedOn('Chrome on Windows')).toBe('Chrome on Windows');
		expect(playedOn('Stash on ')).toBe('Stash on ');
	});
});
