/**
 * The "Community on Home" switch (Settings › General): the core keeps it (`/api/settings/community`, on unless switched off). While
 * it is off nothing in the window asks the share service about Community. Read once; Home and Settings share this one.
 */
import { communitySettings, setCommunitySettings } from '../core';
import { ui } from '../ui/state.svelte';
import { communityState } from './live.svelte';
import { communityOff, communityShown } from './visible';

class CommunityHome {
	/** null until the core has said. */
	on = $state<boolean | null>(null);
	private asked: Promise<void> | null = null;

	/** Reads the switch (once). A core that does not answer leaves it on, as a core that never heard of it would. */
	load(): Promise<void> {
		return (this.asked ??= communitySettings().then(
			(s) => void (this.on = s.on),
			() => void (this.on ??= true)
		));
	}

	/** Sets it; the screen shows the change at once and takes it back if the core refuses. */
	async set(on: boolean): Promise<void> {
		const was = this.on;
		this.on = on;
		try {
			this.on = (await setCommunitySettings(on)).on;
		} catch {
			this.on = was;
			ui.toast('Couldn’t change that. Try again.');
		}
	}

	private get where() {
		return { local: ui.local, modeKnown: ui.mode !== undefined, offline: ui.offline, on: this.on, unavailable: communityState.unavailable };
	}
	/** Why Community isn't on Home now, or null. */
	get off() {
		return communityOff(this.where);
	}
	/** Whether Home shows its Community section. */
	get shown(): boolean {
		return communityShown(this.where);
	}
}

export const communityHome = new CommunityHome();
