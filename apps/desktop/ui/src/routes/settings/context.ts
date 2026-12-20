// What Settings search may show in this window: the conditions the pages draw their rows under (see Need in search-index.ts).
import { measuring } from '../../lib/core';
import { R } from '../../lib/desktop/radio.svelte';
import { S, ui } from '../../lib/ui/state.svelte';
import type { Ctx } from './search-index';
import { prefs } from './prefs.svelte';

export const settingsCtx = (): Ctx => ({
	online: !ui.local,
	accounts: !!ui.accounts,
	signedIn: !!ui.account?.signedIn,
	sound: S.v.available,
	outputs: (prefs.outs?.devices?.length ?? 0) > 1,
	tuning: !!S.v.tuningAvailable,
	radio: R.available,
	shortcuts: prefs.shortcutsOk === true,
	room: prefs.room != null,
	window: !measuring,
	discord: prefs.discord?.available === true
});
