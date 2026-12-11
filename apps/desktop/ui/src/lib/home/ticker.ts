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
