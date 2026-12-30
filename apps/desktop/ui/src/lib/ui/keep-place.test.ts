import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type Snap = { id: string; capture: () => number; restore: (v: number) => void; reset: () => void };
const h = vi.hoisted(() => ({ snaps: [] as unknown[] }));
vi.mock('$app/navigation', () => ({ snapshot: (s: unknown) => h.snaps.push(s) }));

import { FILL_MS, keepPlace, landAt } from './keep-place';

/** What the observers were told to call, while they are on. */
let watching: Set<() => void>;
beforeEach(() => {
	vi.useFakeTimers();
	watching = new Set();
	vi.stubGlobal(
		'ResizeObserver',
		class {
			constructor(private readonly seen: () => void) {}
			observe = () => void watching.add(this.seen);
			disconnect = () => void watching.delete(this.seen);
		}
	);
});
afterEach(() => {
	vi.useRealTimers();
	vi.unstubAllGlobals();
});

/** A column 700 high showing a page `tall` high: like the browser's, it scrolls no further than its end. */
function column(tall: number) {
	let y = 0;
	const c = {
		clientHeight: 700,
		scrollHeight: tall,
		firstElementChild: {} as Element,
		get scrollTop() {
			return Math.min(y, Math.max(0, c.scrollHeight - c.clientHeight));
		},
		set scrollTop(v: number) {
			y = Math.min(v, Math.max(0, c.scrollHeight - c.clientHeight));
		},
		/** The page's content is as tall as this now, and the observers hear of it. */
		grow(to: number) {
			c.scrollHeight = to;
			c.scrollTop = y;
			for (const seen of [...watching]) seen();
		}
	};
	return c;
}

describe('landing where the listener was', () => {
	it('goes there at once on a page that is there, and leaves it alone after that', () => {
		const c = column(3000);
		expect(landAt(c, 900).wanted()).toBe(null);
		expect(c.scrollTop).toBe(900);
		expect(watching.size).toBe(0);
	});

	it('waits for a page that is still filling', () => {
		const c = column(700); // "Loading…"
		const l = landAt(c, 900);
		expect([c.scrollTop, l.wanted()]).toEqual([0, 900]);
		c.grow(1200);
		expect([c.scrollTop, l.wanted()]).toEqual([500, 900]);
		c.grow(2600);
		expect([c.scrollTop, l.wanted()]).toEqual([900, null]);
		c.grow(4000);
		expect(c.scrollTop).toBe(900);
	});

	it('ends with the first scroll of anyone else', () => {
		const c = column(1200);
		const l = landAt(c, 900);
		c.scrollTop = 120;
		c.grow(2600);
		expect([c.scrollTop, l.wanted()]).toEqual([120, null]);
		c.grow(3000);
		expect(c.scrollTop).toBe(120);
	});

	it('is not put off by a page that gets shorter first', () => {
		const c = column(1200);
		landAt(c, 900);
		c.grow(800);
		c.grow(2600);
		expect(c.scrollTop).toBe(900);
	});

	it('gives up on a page that stays short', () => {
		const c = column(700);
		const l = landAt(c, 900);
		vi.advanceTimersByTime(FILL_MS);
		expect(l.wanted()).toBe(null);
		c.grow(2600);
		expect(c.scrollTop).toBe(0);
	});
});

describe('the place kept with a step of the history', () => {
	it('is the column’s, and still the one wanted when a page is left before it had filled', () => {
		const c = column(3000);
		keepPlace(() => c as unknown as HTMLElement);
		const snap = h.snaps.at(-1) as Snap;
		c.scrollTop = 640;
		expect(snap.capture()).toBe(640);
		c.grow(700);
		snap.restore(640);
		expect([c.scrollTop, snap.capture()]).toEqual([0, 640]);
		// A new page: nothing of the old one's is still on its way.
		snap.reset();
		c.grow(3000);
		expect([c.scrollTop, snap.capture()]).toEqual([0, 0]);
	});
});
