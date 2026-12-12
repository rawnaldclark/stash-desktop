/**
 * Home's ticker tape: the station's announcements (and the donors from before the Ko-fi webhook) as one scrolling strip. The same
 * words and rules as the web player (`lib/support.ts`) and the phone (`TickerTape.kt`).
 * The live supporters come through the core (`/api/supporters`: the page never reaches the network itself); any failure, or being
 * offline, leaves the early supporters alone, as the web player does.
 */

export type Supporter = { name: string; amountUsd: number; message: string };
export type TickerSegment = { kind: 'shout'; name: string; amount: string; message: string } | { kind: 'note'; text: string };

/** Donors from before the Ko-fi webhook (the phone's HomeScreen.kt LEGACY_SUPPORTERS): they always ride the tape. */
export const LEGACY_SUPPORTERS: Supporter[] = [
	{ name: 'Cedric', amountUsd: 10, message: 'Just downloaded Stash to replace Spotify. This is amazing bro. Thanks for your work.' },
	{ name: 'Slowcab', amountUsd: 5, message: 'Amazing work! Keep sticking it to the man!' },
	{ name: 'RucaNebas', amountUsd: 5, message: 'Awesome application! I hope continuous improvement and support' }
];

/** The support page the core opens on a click (the web's `SUPPORT.kofi`); the page only opens it itself when the core gives it back. */
export const SUPPORT_URL = 'https://ko-fi.com/rawnald';

/** The core's answer cleaned as the web's `checkSupporters` does: nameless entries out, whole non-negative dollars, at most 500; null when it is not a list. */
export function checkSupporters(j: unknown): Supporter[] | null {
	const list = (j as { supporters?: unknown } | null)?.supporters;
	if (!Array.isArray(list)) return null;
	const str = (v: unknown, max: number) => (typeof v === 'string' ? v.slice(0, max).trim() : '');
	return list
		.slice(0, 500)
		.map((s: Record<string, unknown> | null) => ({ name: str(s?.name, 40), amountUsd: Number.isInteger(s?.amountUsd) ? Math.max(0, s!.amountUsd as number) : 0, message: str(s?.message, 280) }))
		.filter((s) => s.name);
}

/** The live supporters from `ask` (the core's route), or null on any failure (offline, the tip jar down, a bad answer): then only the early ones show. */
export async function loadSupporters(ask: () => Promise<unknown>): Promise<Supporter[] | null> {
	try {
		return checkSupporters(await ask());
	} catch {
		return null;
	}
}

/** This app's name in an announcement's `apps` filter. */
export const TICKER_APP = 'desktop';

/** A remote announcement (the tip jar's, passed through the core cleaned): plain text, optional inclusive `YYYY-MM-DD` days and app list. */
export type Announcement = { id: string; text: string; from?: string; until?: string; apps?: string[] };
/** What the core sent about announcements: `announcements` null = none sent (keep the built-in lines), `[]` = no announcements. */
export type RemoteTicker = { supporters: Supporter[]; announcements: Announcement[] | null; every: number | null };

const DAY = /^\d{4}-\d{2}-\d{2}$/;

/** The announcements of the core's answer, checked again (the core cleans them): null when the field is not a list; bad entries out. */
export function checkAnnouncements(j: unknown): Announcement[] | null {
	const list = (j as { announcements?: unknown } | null)?.announcements;
	if (!Array.isArray(list)) return null;
	const out: Announcement[] = [];
	for (const a of list.slice(0, 50) as (Record<string, unknown> | null)[]) {
		const text = typeof a?.text === 'string' ? a.text.slice(0, 280).trim() : '';
		if (!text) continue;
		const one: Announcement = { id: typeof a?.id === 'string' ? a.id : '', text };
		if (typeof a?.from === 'string' && DAY.test(a.from)) one.from = a.from;
		if (typeof a?.until === 'string' && DAY.test(a.until)) one.until = a.until;
		if (Array.isArray(a?.apps)) one.apps = a.apps.filter((x): x is string => typeof x === 'string');
		out.push(one);
	}
	return out;
}

/** The announcement cadence, when the core sent a whole number from 1 to 50. */
export const checkEvery = (j: unknown): number | null => {
	const n = (j as { every?: unknown } | null)?.every;
	return typeof n === 'number' && Number.isInteger(n) && n >= 1 && n <= 50 ? n : null;
};

/** The core's whole answer: supporters, and the remote announcements and cadence when sent; null on any failure. */
export async function loadTicker(ask: () => Promise<unknown>): Promise<RemoteTicker | null> {
	try {
		const j = await ask();
		const supporters = checkSupporters(j);
		return supporters ? { supporters, announcements: checkAnnouncements(j), every: checkEvery(j) } : null;
	} catch {
		return null;
	}
}

/** Today on the device, `YYYY-MM-DD`. */
export const today = (now = new Date()) => `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}-${String(now.getDate()).padStart(2, '0')}`;

/**
 * The lines and cadence the tape carries. The remote list (when the core sent one) replaces the built-in lines, even when empty; its entries
 * are kept when `day` is within their from/until (inclusive) and this app is in their `apps` (none = every app). With no remote list the
 * built-in lines stay, as before; the remote cadence is used when sent.
 */
export function resolveAnnouncements(remote: Pick<RemoteTicker, 'announcements' | 'every'> | null, day = today()): { texts: string[]; every: number } {
	const every = remote?.every ?? ANNOUNCEMENT_EVERY;
	if (!remote?.announcements) return { texts: TICKER_ANNOUNCEMENTS, every };
	const texts = remote.announcements
		.filter((a) => (!a.from || a.from <= day) && (!a.until || day <= a.until) && (!a.apps || a.apps.includes(TICKER_APP)))
		.map((a) => a.text);
	return { texts, every };
}

/** The station voice between shout-outs, in rotation order. */
export const TICKER_ANNOUNCEMENTS = [
	'Stash is a community powered open-source project dedicated to the love and growth of music. Thank you to our supporters.',
	'Supporting your favorite artists can cost as little as 50¢. On Bandcamp, buying a track is simple and the money goes straight to the artist.'
];
export const ANNOUNCEMENT_EVERY = 3;
/** The tape's speed, as the phone's. */
export const PIXELS_PER_SECOND = 31;
/** The slowest a pass may run, in seconds. */
export const MIN_SECONDS = 20;

/**
 * One announcement after every `every` supporters (cycling), and any announcement not used yet at the end, so each pass of the
 * tape carries the whole station voice even with a handful of supporters.
 */
export function tickerSegments(supporters: Supporter[], announcements: string[] = TICKER_ANNOUNCEMENTS, every = ANNOUNCEMENT_EVERY): TickerSegment[] {
	const out: TickerSegment[] = [];
	let next = 0;
	supporters.forEach((s, i) => {
		out.push({ kind: 'shout', name: s.name, amount: `$${s.amountUsd}`, message: s.message });
		if ((i + 1) % every === 0 && announcements.length) out.push({ kind: 'note', text: announcements[next++ % announcements.length]! });
	});
	while (next < announcements.length) out.push({ kind: 'note', text: announcements[next++]! });
	return out;
}

/** Live supporters first, then the legacy ones not already among them (by name, ignoring case). */
export function withLegacy(live: Supporter[]): Supporter[] {
	const names = new Set(live.map((s) => s.name.toLowerCase()));
	return [...live, ...LEGACY_SUPPORTERS.filter((s) => !names.has(s.name.toLowerCase()))];
}

/** Seconds for one pass of a tape `width` pixels wide. */
export const passSeconds = (width: number) => Math.max(MIN_SECONDS, Math.round(width / PIXELS_PER_SECOND));
