/**
 * Whether Home shows Community, and whether its live strip does: the rules in one place so they are tested (visible.test.ts).
 * Community is for the streaming app: never in local-files mode, never while Stash is offline, and not when the listener switched
 * it off (Settings › General, `/api/settings/community`; on unless switched off). The switch hides the whole section, the strip too.
 */
export type Where = {
	/** Local-files mode: nothing here talks to the internet. */
	local: boolean;
	/** The core has said how Stash runs (false until it has: nothing is asked before, so local-files mode never asks at all). Default true. */
	modeKnown?: boolean;
	offline: boolean;
	/** The switch; null until the core has said (nothing shows, and nothing is asked, until it has). */
	on: boolean | null;
	/** An answer said Community can't be used now. */
	unavailable?: 'off' | 'offline' | null;
};

/** Why Community isn't shown, or null when it is. */
export function communityOff(w: Where): 'local' | 'offline' | 'switched-off' | 'unknown' | null {
	if (w.local) return 'local';
	if (w.modeKnown === false) return 'unknown';
	if (w.offline || w.unavailable === 'offline') return 'offline';
	if (w.on === null) return 'unknown';
	if (!w.on || w.unavailable === 'off') return 'switched-off';
	return null;
}

export const communityShown = (w: Where): boolean => communityOff(w) === null;

/** The live strip: Sessions are built in, the service has them on, and Stash is not offline from them. */
export const stripShown = (s: { enabled: boolean; on: boolean | null; offline: boolean }): boolean => s.enabled && s.on !== false && !s.offline;
