/**
 * The live strip on Home: the sessions on the air as cards, the stations this computer follows first, then the rest in the service's
 * order (most voted and listened to first). A followed station that is also in the directory shows once.
 */
import type { FollowedStation, Live, LiveSession, StationSummary } from './rules';

export type StripCard = { station: StationSummary; live: Live };

/** How many live cards the strip holds before its last "Go live" and "All sessions" cards. */
export const STRIP_MAX = 12;

export function stripCards(following: readonly FollowedStation[] | null, live: readonly LiveSession[] | null, max = STRIP_MAX): StripCard[] {
	const out: StripCard[] = [];
	const seen = new Set<string>();
	for (const f of following ?? []) {
		if (!f.live || seen.has(f.id)) continue;
		seen.add(f.id);
		out.push({ station: f, live: f.live });
	}
	for (const l of live ?? []) {
		if (seen.has(l.station.id)) continue;
		seen.add(l.station.id);
		out.push({ station: l.station, live: l });
	}
	return out.slice(0, max);
}

/** "3 here", "1 here". */
export const hereText = (n: number): string => `${n} here`;

/** What a live card says is playing. */
export const playingText = (l: Pick<Live, 'paused' | 'track'>): string => (l.paused ? 'Paused' : l.track ? `${l.track.t} · ${l.track.a}` : 'Starting');
