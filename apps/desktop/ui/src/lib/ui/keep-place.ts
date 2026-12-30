/**
 * Back and Forward land where the listener was on the page. Kit keeps the window's own scroll, and the window never scrolls here: the
 * column does (<main>), so its place is kept with each step of the history.
 */
import { snapshot } from '$app/navigation';

type Column = Pick<HTMLElement, 'scrollTop' | 'scrollHeight' | 'clientHeight' | 'firstElementChild'>;

/** How long a page that is still filling (its rows come from YouTube) is followed until it reaches down to the place. */
export const FILL_MS = 10_000;

/**
 * Puts `column` at `place`, and again each time what is in it grows, until it reaches that far. Anyone else's scroll ends it: the
 * listener's own, or a page that shows something of its own. `stop` ends it too; `wanted` is the place still on its way.
 */
export function landAt(column: Column, place: number): { stop: () => void; wanted: () => number | null } {
	let ro: ResizeObserver | undefined;
	let timer: ReturnType<typeof setTimeout> | undefined;
	let put = NaN;
	let going = true;
	const stop = () => {
		going = false;
		ro?.disconnect();
		clearTimeout(timer);
	};
	const go = () => {
		if (!going) return;
		const most = Math.max(0, column.scrollHeight - column.clientHeight);
		if (Math.abs(column.scrollTop - Math.min(put, most)) > 1) return stop();
		column.scrollTop = put = Math.min(place, most);
		if (most >= place - 1) stop();
	};
	go();
	if (going && column.firstElementChild && typeof ResizeObserver !== 'undefined') {
		ro = new ResizeObserver(go);
		ro.observe(column.firstElementChild);
		timer = setTimeout(stop, FILL_MS);
	} else stop();
	return { stop, wanted: () => (going ? place : null) };
}

/** Called once, by the layout, while it is set up. */
export function keepPlace(column: () => HTMLElement | undefined) {
	let last: ReturnType<typeof landAt> | undefined;
	snapshot<number>({
		id: 'main-place',
		// Left again before the page had filled: it is still the place to come back to.
		capture: () => last?.wanted() ?? column()?.scrollTop ?? 0,
		restore(place) {
			last?.stop();
			const el = column();
			last = el && landAt(el, place);
		},
		reset: () => last?.stop()
	});
}
