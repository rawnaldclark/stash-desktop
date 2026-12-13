/**
 * Tuning in to a session from anywhere (the Sessions tab, Home's live strip): the one-time "what should the room call you?" first,
 * then the tune-in; what it said becomes one line; the room opens in the side panel. Shared so both places do exactly the same.
 */
import { ui } from '../ui/state.svelte';
import { session } from './session.svelte';

class TuneIn {
	/** The station waiting on the one-time name question before its first tune-in. */
	naming = $state<string | null>(null);
	draft = $state('');

	async start(id: string): Promise<void> {
		if (session.name === null && !(session.inSession && session.station?.id === id)) {
			this.naming = id;
			return;
		}
		this.naming = null;
		const r = await session.tuneIn(id);
		if (r === 'join') ui.toast('Join Community first: it’s how a session knows you.');
		if (r === 'hosting') ui.toast('You’re live. End your session in the booth to tune in somewhere else.');
		if (r === 'ok') ui.setTab('room');
	}

	/** The name was given (or skipped: an empty name), and the tune-in goes on. */
	answer(name: string): void {
		const id = this.naming;
		session.setName(name);
		if (id) void this.start(id);
	}
}

export const tuneIn = new TuneIn();
