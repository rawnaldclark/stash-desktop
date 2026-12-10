// The widths of the sidebar and the queue panel: what the listener may drag them to, and what is left when the window is too small.
// One place (the shell's grid reads --sw and --qw, set from `fit`); kept on this computer (state.svelte.ts).

/** Sidebar: labelled between `min` and `max`; narrower than that it is the icon rail. */
export const SIDE = { def: 216, min: 180, max: 360, rail: 72 } as const;
/** Queue panel: `def` is the width of an M window (under 1100 px) until the listener drags it. */
export const QUEUE = { def: 340, defM: 280, min: 280, max: 560 } as const;
/** The middle (the pages) is never squeezed under this. */
export const MAIN_MIN = 480;
/** One arrow-key step on a handle. */
export const STEP = 16;

const num = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, Math.round(n)));
export const clampSide = (w: number) => num(w, SIDE.min, SIDE.max);
export const clampQueue = (w: number) => num(w, QUEUE.min, QUEUE.max);
/** A stored width back from localStorage: a number in range, else none (the default). */
export function readWidth(v: string | null, clamp: (w: number) => number): number | null {
	const n = v === null || v.trim() === '' ? NaN : Number(v);
	return Number.isFinite(n) ? clamp(n) : null;
}
/** The sidebar edge dragged to `x` px from the window's left: the rail below the midpoint of the rail and the narrowest label width. */
export const dragSide = (x: number): number | 'rail' => (x < (SIDE.rail + SIDE.min) / 2 ? 'rail' : clampSide(x));

export type Fit = { w: number; sideW: number | null; queueW: number | null; folded: boolean; small: boolean; panelOpen: boolean };
/** The widths in use: the listener's (or the defaults), the queue then the sidebar taking the loss when the window leaves the middle under MAIN_MIN. */
export function fit(f: Fit): { side: number; queue: number } {
	const rail = f.folded || f.small;
	let side = rail ? SIDE.rail : (f.sideW ?? SIDE.def);
	let queue = f.panelOpen ? (f.queueW ?? (f.small ? QUEUE.defM : QUEUE.def)) : 0;
	let over = side + queue + MAIN_MIN - f.w;
	if (over > 0 && queue > 0) {
		const q = Math.max(QUEUE.min, queue - over);
		over -= queue - q;
		queue = q;
	}
	if (over > 0 && !rail) side = Math.max(SIDE.min, side - over);
	return { side, queue };
}
/** How far the sidebar may be dragged out, and the queue, in this window. */
export const sideRoom = (w: number, queue: number) => Math.max(SIDE.min, Math.min(SIDE.max, w - MAIN_MIN - queue));
export const queueRoom = (w: number, side: number) => Math.max(QUEUE.min, Math.min(QUEUE.max, w - MAIN_MIN - side));
