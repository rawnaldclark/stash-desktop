/**
 * Stash accounts in the window, between the screens: what the core last said of the account (`ui.account`, which the header's
 * pill and Settings follow) and of the mirror (`M.view`), read when the window starts and each time it comes to the front.
 * Coming to the front also asks the core for a mirror run (at most every 30 s, the core's rule).
 *
 * What is said once, as a toast: a password changed on another device; a likes question waiting (when the sign-in isn't on
 * screen to ask it); unlikes held back. The account page says them again, with what to do.
 */
import { goto } from '$app/navigation';
import { ui } from '../ui/state.svelte';
import * as acct from './account-client';
import type { AccountView, MirrorView } from './account-client';
import { fmt } from './words';

/** The mirror as the core last said. */
export const M = $state<{ view: MirrorView | null }>({ view: null });

let toldPassword = false;
let toldHeld = 0;
let toldQuestion = false;

/** Takes in what the core said of the account: the pill follows it, and what is said once is said. */
export function took(v: AccountView): AccountView {
	ui.account = v;
	if (!v.available) return v;
	if (v.passwordChanged && !toldPassword) {
		toldPassword = true;
		ui.toast('Password changed on another device.');
	}
	// Signed in with the recovery code and left before setting a new password: that step comes back.
	if (v.signedIn && v.mustSetPassword && !ui.accountFlow && !ui.local) ui.accountFlow = 'password';
	return v;
}

/** Takes in what the core said of the mirror. */
export function tookMirror(m: MirrorView): MirrorView {
	M.view = m;
	if (!ui.account?.signedIn || ui.accountFlow) return m;
	if (m.question && !toldQuestion) {
		toldQuestion = true;
		ui.toast('This computer has likes your Stash doesn’t have yet. Choose what to do.', { label: 'Choose', run: () => (ui.accountFlow = 'likes') });
	}
	if (!m.question) toldQuestion = false;
	if (m.heldRemovals > 0 && m.heldRemovals !== toldHeld) {
		toldHeld = m.heldRemovals;
		ui.toast(`Your Stash is holding ${fmt(m.heldRemovals)} ${m.heldRemovals === 1 ? 'unlike' : 'unlikes'} from this computer.`, { label: 'Choose', run: () => void goto('/settings?c=stash') });
	}
	if (!m.heldRemovals) toldHeld = 0;
	return m;
}

/** Reads the account (and, signed in, asks the account itself once: a password changed elsewhere, the 4-month line). */
export async function readAccount(): Promise<void> {
	try {
		const v = took(await acct.view());
		if (v.available && v.signedIn && !v.offline) took(await acct.refresh());
		if (v.available && (v.signedIn || v.linked)) tookMirror(await acct.mirror());
	} catch {
		/* the core is not answering: as it was */
	}
}

/** The window came to the front: a mirror run (the core keeps it to one every 30 s), and the account read again (it may have
 *  been signed out on another device). */
export async function cameToFront(): Promise<void> {
	if (!ui.accounts || ui.offline) return;
	try {
		const v = took(await acct.view());
		if (v.signedIn || v.linked) tookMirror(await acct.front());
	} catch {
		/* as it was */
	}
}
