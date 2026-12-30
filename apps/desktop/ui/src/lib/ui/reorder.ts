/**
 * Drag-and-drop reordering for a vertical list of rows (Up next, playlists), as a Svelte action.
 *
 * - The row is picked up by its HANDLE only (pointer events: mouse, touch and pen alike; the handle has `touch-action: none`), so a swipe
 *   or flick anywhere else on the row scrolls the page and never starts a drag, a play or a remove.
 * - Nothing moves until the pointer has travelled a few pixels; a tap on the handle does nothing, and the click that follows a drag is swallowed.
 * - The dragged row follows the pointer; the rows it passes slide aside (transforms only, compositor-friendly). The list is not touched
 *   until the drop, when `onmove(from, to)` is called once with row positions inside the list.
 * - Near the top or bottom edge of the scrolling ancestor the list scrolls by itself, faster the closer the pointer is to the edge. The
 *   edge is where the list stops showing: the player bar floats over its last rows (`--bar-clear`, `--pick-clear`). The dragged row stays
 *   above it wherever the pointer goes, and the wheel scrolls the list from anywhere in the window.
 * - Escape (or a cancelled pointer) puts everything back with no change.
 * - Keyboard: ArrowUp / ArrowDown on a focused handle moves that row by one (the menus have Move up / Move down too). The keyboard stays
 *   with the row, not with the place: the list has the move a moment later, and may draw the row anew (`stepper`).
 * - A long list draws only the rows that show (`WindowRows.svelte`, `windowed`): rows come and go under a drag that scrolls, so each one's
 *   place is read off it (`data-at`), and the dragged one is held in the page however far the list scrolls.
 */
import { tick } from 'svelte';

export interface ReorderOptions {
	/** Selector of the rows (children of the node), in list order. */
	row: string;
	/** Selector of the drag handle inside a row. */
	handle: string;
	/** Called once per completed move; `from` and `to` are positions among the rows. A promise: done once the list has the move. */
	onmove: (from: number, to: number) => unknown;
	disabled?: boolean;
	/** The rows are a `WindowRows`': `count` in all, each `rowHeight` tall and with its place in `data-at`. `hold` keeps the row at a place
	 *  in the page (its `held`); null lets it go. `key`: what is at a place now, to know a moved row by once it is drawn anew. */
	windowed?: { count: number; rowHeight: number; hold: (at: number | null) => void; key: (at: number) => string | undefined };
}

/** Pixels the pointer must travel before a press on the handle becomes a drag. */
export const DRAG_SLOP = 4;
/** Distance from the scroller's edge where autoscroll starts, and its top speed in px per frame. */
export const EDGE = 64;
export const MAX_SPEED = 18;

/**
 * Where the dragged row lands: its centre against the midpoints of the others. `mids` and `centre` share one coordinate space.
 * The row goes before every row whose midpoint it has passed upward, after every one it has passed downward.
 */
export function targetIndex(mids: number[], from: number, centre: number): number {
	let to = from;
	for (let j = from - 1; j >= 0; j--) if (centre < mids[j]!) to = j;
	for (let j = from + 1; j < mids.length; j++) if (centre > mids[j]!) to = j;
	return to;
}

/**
 * Which place of a windowed list the `k`th row drawn sits at, before any transform: its own, but for a held row the list has scrolled
 * away from, which is drawn next to the nearest row that shows. `at`: the places of the rows drawn, in the page's order.
 */
export function sitsAt(at: number[], k: number): number {
	const own = at[k]!;
	const [before, after] = [at[k - 1], at[k + 1]];
	if (k === 0 && after !== undefined) return after - 1;
	if (k === at.length - 1 && before !== undefined) return before + 1;
	return own;
}

/** Autoscroll speed (px per frame, signed) for a pointer at `y` with the scroller spanning [top, bottom]. */
export function edgeSpeed(y: number, top: number, bottom: number): number {
	if (y < top + EDGE) return -MAX_SPEED * Math.min(1, (top + EDGE - y) / EDGE);
	if (y > bottom - EDGE) return MAX_SPEED * Math.min(1, (y - (bottom - EDGE)) / EDGE);
	return 0;
}

/** How far a dragged row goes from where it was picked up (`top`, `size` tall) for a pointer that went `by`: it stays in what shows of
 *  the list, but may stay as far out of it as it was. */
export function keptIn(top: number, size: number, by: number, view: { top: number; bottom: number }): number {
	const highest = Math.min(view.top, top);
	const lowest = Math.max(view.bottom, top + size) - size;
	return Math.max(highest, Math.min(lowest, top + by)) - top;
}

/** The place nearest `near`, of `count`, that `is` says yes to; -1 for none. */
export function nearest(near: number, count: number, is: (at: number) => boolean): number {
	for (let d = 0; d < Math.max(near + 1, count - near); d++) {
		if (near - d >= 0 && near - d < count && is(near - d)) return near - d;
		if (near + d < count && is(near + d)) return near + d;
	}
	return -1;
}

/** How long a list may take to show a move after its promise is done, before the move counts as refused: this often, this many times. */
const LOOK_MS = 25;
const LOOKS = 20;

/**
 * Moves one row step by step, press by press (the arrow keys). A step goes out once the list shows the one before it, from where the row
 * is then: a press that came sooner would move whatever is at the old place. Presses meanwhile are kept and go together; a key held
 * down (`repeat`) adds none, so the row stops where it is when the key comes up. A step the list refuses drops the ones waiting.
 */
export function stepper<R>(list: {
	/** Where the row is now (-1: gone). `near`: where it should be. */
	place: (row: R, near: number) => number;
	count: () => number;
	move: (from: number, to: number) => unknown;
	/** The row landed, or the steps ended. */
	landed?: (row: R) => void;
}) {
	let now: { row: R; to: number; owed: number } | null = null;

	async function go(mine: NonNullable<typeof now>) {
		while (now === mine && mine.owed) {
			const from = list.place(mine.row, mine.to);
			const last = list.count() - 1;
			const to = Math.max(0, Math.min(last, from + mine.owed));
			mine.owed = 0;
			if (from < 0 || last < 0 || to === from) break;
			mine.to = to;
			try {
				await list.move(from, to);
			} catch {
				/* said where it was refused */
			}
			for (let n = 0; n < LOOKS && now === mine && list.place(mine.row, to) !== to; n++) await new Promise((r) => setTimeout(r, LOOK_MS));
			if (now !== mine) return;
			if (list.place(mine.row, to) !== to) break;
			if (mine.owed) list.landed?.(mine.row);
		}
		if (now !== mine) return;
		list.landed?.(mine.row);
		now = null;
	}

	return {
		/** The row being moved, and where it goes. */
		get now(): { readonly row: R; readonly to: number } | null {
			return now;
		},
		/** An arrow key on the row at `at`: one place up (-1) or down (1). */
		press(row: R, at: number, step: 1 | -1, repeat = false) {
			if (now) {
				if (!repeat) now.owed += step;
				return;
			}
			now = { row, to: at, owed: step };
			void go(now);
		},
		/** The steps end here: the one on its way is done, the ones waiting are not. */
		stop() {
			now = null;
		}
	};
}

function scrollParent(el: HTMLElement): HTMLElement {
	for (let p = el.parentElement; p; p = p.parentElement) {
		const oy = getComputedStyle(p).overflowY;
		if ((oy === 'auto' || oy === 'scroll') && p.scrollHeight > p.clientHeight) return p;
	}
	return (document.scrollingElement as HTMLElement) ?? document.documentElement;
}

/** What shows of a scroller, in the window: down to what floats over its end. A list in a dialog has nothing over it (no `--bar-clear`). */
function viewOf(scroller: HTMLElement): { top: number; bottom: number } {
	const { top, bottom } = scroller === document.scrollingElement ? { top: 0, bottom: innerHeight } : scroller.getBoundingClientRect();
	const style = getComputedStyle(scroller);
	const bar = parseFloat(style.getPropertyValue('--bar-clear'));
	return { top, bottom: Number.isNaN(bar) ? bottom : bottom - bar - (parseFloat(style.getPropertyValue('--pick-clear')) || 0) };
}

export function reorder(node: HTMLElement, initial: ReorderOptions) {
	let o = initial;
	let cleanup: (() => void) | null = null;

	const rowsOf = () => [...node.querySelectorAll<HTMLElement>(o.row)];
	/** A row's place in the whole list. */
	const placeOf = (r: HTMLElement, rows: HTMLElement[]) => (o.windowed ? Number(r.dataset.at) : rows.indexOf(r));

	function start(e: PointerEvent) {
		if (o.disabled || cleanup || (e.pointerType === 'mouse' && e.button !== 0)) return;
		const h = (e.target as Element | null)?.closest<HTMLElement>(o.handle);
		if (!h || !node.contains(h)) return;
		const rows = rowsOf();
		const row = h.closest<HTMLElement>(o.row);
		const from = row ? placeOf(row, rows) : -1;
		if (!row || !(from >= 0)) return;
		endSteps();
		const w = o.windowed;
		e.preventDefault(); // no text selection, no focus jump, no emulated mouse events
		const scroller = scrollParent(node);
		const startScroll = scroller.scrollTop;
		// As far as the list itself reaches: the row being dragged makes the page longer, and would be scrolled after for ever.
		const maxScroll = Math.max(startScroll, scroller.scrollHeight - scroller.clientHeight);
		const startY = e.clientY;
		// Row geometry in content coordinates (viewport top + scrollTop), measured once: nothing else moves while dragging.
		const boxOf = (r: HTMLElement) => {
			const b = r.getBoundingClientRect();
			return { top: b.top + startScroll, h: b.height };
		};
		const own = boxOf(row);
		const geo = w ? Array.from({ length: w.count }, (_, j) => ({ top: own.top + (j - from) * w.rowHeight, h: w.rowHeight })) : rows.map(boxOf);
		const mids = geo.map((g) => g.top + g.h / 2);
		const size = geo[from]!.h;
		let y = startY;
		let active = false;
		let to = from;
		let raf = 0;
		let view = viewOf(scroller);

		const paint = () => {
			const off = keptIn(own.top - startScroll, size, y - startY, view) + (scroller.scrollTop - startScroll);
			to = targetIndex(mids, from, mids[from]! + off);
			const shown = w ? rowsOf() : rows;
			const at = shown.map((r, j) => (w ? Number(r.dataset.at) : j));
			shown.forEach((r, k) => {
				const j = at[k]!;
				if (j === from) {
					const aside = w ? (from - sitsAt(at, k)) * size : 0;
					r.style.transform = `translate3d(0, ${off + aside}px, 0)`;
					return;
				}
				const shift = to > from && j > from && j <= to ? -size : to < from && j < from && j >= to ? size : 0;
				r.style.transform = shift ? `translate3d(0, ${shift}px, 0)` : '';
			});
		};
		const loop = () => {
			raf = 0;
			if (!active) return;
			view = viewOf(scroller);
			const v = edgeSpeed(y, view.top, view.bottom);
			if (v) scroller.scrollTop = Math.min(maxScroll, scroller.scrollTop + v);
			paint();
			raf = requestAnimationFrame(loop);
		};
		const begin = () => {
			active = true;
			row.classList.add('rd-drag');
			node.classList.add('rd-active');
			raf = requestAnimationFrame(loop);
		};
		const clear = () => {
			cancelAnimationFrame(raf);
			node.classList.remove('rd-active');
			for (const r of w ? new Set([...rows, ...rowsOf()]) : rows) {
				r.classList.remove('rd-drag');
				r.style.transform = '';
			}
		};
		const onMove = (ev: PointerEvent) => {
			if (ev.pointerId !== e.pointerId) return;
			y = ev.clientY;
			if (!active && Math.abs(y - startY) > DRAG_SLOP) begin();
			if (active) {
				ev.preventDefault();
				paint();
			}
		};
		const finish = (commit: boolean) => {
			const wasActive = active;
			active = false;
			h.removeEventListener('pointermove', onMove);
			h.removeEventListener('pointerup', onUp);
			h.removeEventListener('pointercancel', onCancel);
			h.removeEventListener('lostpointercapture', onCancel);
			window.removeEventListener('keydown', onKey, true);
			window.removeEventListener('wheel', onWheel, true);
			try {
				h.releasePointerCapture(e.pointerId);
			} catch {
				/* already released */
			}
			if (wasActive) {
				// The click that follows a drag is not a press on anything.
				const swallow = (ev: Event) => ev.stopPropagation();
				window.addEventListener('click', swallow, { capture: true, once: true });
				setTimeout(() => window.removeEventListener('click', swallow, true), 0);
			}
			const move = commit && wasActive && to !== from ? to : -1;
			w?.hold(null);
			if (move >= 0) o.onmove(from, move);
			// Rows that survive the re-render drop their transforms only after it, so nothing flashes back to the old place.
			if (move >= 0) void tick().then(clear);
			else clear();
			cleanup = null;
		};
		const onUp = (ev: PointerEvent) => ev.pointerId === e.pointerId && finish(true);
		const onCancel = () => finish(false);
		const onKey = (ev: KeyboardEvent) => {
			if (ev.key === 'Escape') {
				ev.preventDefault(); // a list in a dialog: the drag ends, the dialog stays
				ev.stopPropagation();
				finish(false);
			}
		};
		/** Over the player bar, or another list, the wheel is still for the list being sorted. */
		const onWheel = (ev: WheelEvent) => {
			if (!active || ev.ctrlKey || scroller.contains(ev.target as Node | null)) return;
			ev.preventDefault();
			scroller.scrollTop += ev.deltaY * (ev.deltaMode === 1 ? size : ev.deltaMode === 2 ? view.bottom - view.top : 1);
		};
		w?.hold(from);
		h.setPointerCapture(e.pointerId);
		h.addEventListener('pointermove', onMove);
		h.addEventListener('pointerup', onUp);
		h.addEventListener('pointercancel', onCancel);
		h.addEventListener('lostpointercapture', onCancel);
		window.addEventListener('keydown', onKey, true);
		window.addEventListener('wheel', onWheel, { capture: true, passive: false });
		cleanup = () => finish(false);
	}

	/** A row under the arrow keys: a windowed list draws it anew at its new place, so it is known by its key there. */
	type Stepped = { el: HTMLElement; key?: string; near: number };
	const stepPlace = (r: Stepped, near: number) => {
		const w = o.windowed;
		if (w) return nearest(near, w.count, (at) => w.key(at) === r.key);
		return r.el.isConnected ? placeOf(r.el, rowsOf()) : -1;
	};
	const steps = stepper<Stepped>({
		place: stepPlace,
		count: () => (o.disabled ? 0 : o.windowed?.count ?? rowsOf().length),
		move: (from, to) => {
			last!.near = to;
			return o.onmove(from, to);
		},
		landed: () => {
			// (the place is known before the page is drawn)
			void tick().then(() => {
				follow();
				if (!steps.now) drawnAnew.disconnect();
			});
		}
	});
	function endSteps() {
		steps.stop();
		drawnAnew.disconnect();
	}
	let last: Stepped | null = null;
	/** The keyboard stays on the row's handle, wherever the row was drawn, and the row stays in what shows of the list. */
	function follow() {
		if (!last) return;
		const at = stepPlace(last, last.near);
		const el = o.windowed ? rowsOf().find((r) => Number(r.dataset.at) === at) : at < 0 ? undefined : last.el;
		if (!el) return;
		last.el = el;
		const focused = document.activeElement;
		if (focused && !focused.contains(node) && !el.contains(focused)) return endSteps(); // the listener went elsewhere
		const h = el.querySelector<HTMLElement>(o.handle);
		if (h && h !== focused) h.focus({ preventScroll: true });
		const scroller = scrollParent(node);
		const view = viewOf(scroller);
		const box = el.getBoundingClientRect();
		// one row more than itself, so the next step shows too
		if (box.bottom + box.height > view.bottom) scroller.scrollTop += box.bottom + box.height - view.bottom;
		else if (box.top - box.height < view.top) scroller.scrollTop -= view.top - (box.top - box.height);
	}
	/** Rows drawn anew take the keyboard's focus with them: it is back before the next key. */
	const drawnAnew = new MutationObserver(follow);

	function key(e: KeyboardEvent) {
		if (o.disabled || (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') || e.altKey || e.ctrlKey || e.metaKey) return;
		const h = (e.target as Element | null)?.closest<HTMLElement>(o.handle);
		const el = h?.closest<HTMLElement>(o.row);
		if (!el) return;
		e.preventDefault();
		e.stopPropagation();
		const at = placeOf(el, rowsOf());
		if (cleanup || !(at >= 0)) return;
		if (steps.now && last?.el !== el) return; // another row's step is on its way
		if (!steps.now) {
			last = { el, key: o.windowed?.key(at), near: at };
			drawnAnew.observe(node, { childList: true, subtree: true });
		}
		steps.press(last!, at, e.key === 'ArrowUp' ? -1 : 1, e.repeat);
	}

	node.addEventListener('pointerdown', start);
	node.addEventListener('keydown', key);
	return {
		update(next: ReorderOptions) {
			o = next;
		},
		destroy() {
			node.removeEventListener('pointerdown', start);
			node.removeEventListener('keydown', key);
			endSteps();
			cleanup?.();
		}
	};
}
