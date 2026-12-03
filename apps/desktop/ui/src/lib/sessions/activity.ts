/**
 * What the room did, kept for the whole session (owner 12-02, mockup C: "The room, just now" and See all): each face and phrase,
 * who tuned in, and each request, newest first. A face floats for three seconds and the phrase feed keeps five; this is where
 * the host finds them afterwards. Names are kept as they were then, so someone who left still has theirs.
 */
export type ActivityKind = 'face' | 'phrase' | 'join' | 'request';
export type Activity = { id: number; kind: ActivityKind; who: string; name: string; text: string; at: number };

/** A long session's history stops growing here (the oldest go first). */
export const ACTIVITY_MAX = 500;
/** How many the booth shows under the song. */
export const RECENT_MAX = 4;

let seq = 0;

/** The log with one more, newest first. */
export function noted(log: readonly Activity[], kind: ActivityKind, who: string, name: string, text: string, at = Date.now()): Activity[] {
	return [{ id: ++seq, kind, who, name, text, at }, ...log].slice(0, ACTIVITY_MAX);
}

/** The newest faces and phrases: what "The room, just now" lists. */
export const recent = (log: readonly Activity[]): Activity[] => log.filter((a) => a.kind === 'face' || a.kind === 'phrase').slice(0, RECENT_MAX);

/** The people in `now` who weren't in `before` (the host and this window left out): who just tuned in. */
export function arrivals<M extends { id: string }>(before: readonly M[], now: readonly M[], leaveOut: readonly (string | null)[]): M[] {
	const had = new Set(before.map((m) => m.id));
	return now.filter((m) => !had.has(m.id) && !leaveOut.includes(m.id));
}

/** "now", "3 min", "1 h 05". */
export function agoText(at: number, now = Date.now()): string {
	const min = Math.floor(Math.max(0, now - at) / 60_000);
	if (min < 1) return 'now';
	return min < 60 ? `${min} min` : `${Math.floor(min / 60)} h ${String(min % 60).padStart(2, '0')}`;
}

/** The words after the name: "reacted", "said", "tuned in", "asked for". */
export function verbOf(kind: ActivityKind): string {
	return kind === 'face' ? 'reacted' : kind === 'phrase' ? 'said' : kind === 'join' ? 'tuned in' : 'asked for';
}
