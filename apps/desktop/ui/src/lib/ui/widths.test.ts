import { describe, expect, it } from 'vitest';
import { clampQueue, clampSide, dragSide, fit, MAIN_MIN, QUEUE, queueRoom, readWidth, SIDE, sideRoom } from './widths';

const base = { w: 1440, sideW: null, queueW: null, folded: false, small: false, panelOpen: true };

describe('widths', () => {
	it('clamps to the ranges', () => {
		expect(clampSide(10)).toBe(SIDE.min);
		expect(clampSide(900)).toBe(SIDE.max);
		expect(clampQueue(10)).toBe(QUEUE.min);
		expect(clampQueue(900)).toBe(QUEUE.max);
	});
	it('reads a stored width, or nothing', () => {
		expect(readWidth('250', clampSide)).toBe(250);
		expect(readWidth('9999', clampSide)).toBe(SIDE.max);
		expect(readWidth(null, clampSide)).toBeNull();
		expect(readWidth('', clampSide)).toBeNull();
		expect(readWidth('wide', clampSide)).toBeNull();
	});
	it('snaps the sidebar to the rail under the midpoint', () => {
		expect(dragSide(60)).toBe('rail');
		expect(dragSide(125)).toBe('rail');
		expect(dragSide(127)).toBe(SIDE.min);
		expect(dragSide(250)).toBe(250);
	});
	it('uses the defaults, the rail and a shut panel', () => {
		expect(fit(base)).toEqual({ side: 216, queue: 340 });
		expect(fit({ ...base, folded: true })).toEqual({ side: 72, queue: 340 });
		expect(fit({ ...base, w: 1000, small: true })).toEqual({ side: 72, queue: 280 });
		expect(fit({ ...base, panelOpen: false })).toEqual({ side: 216, queue: 0 });
	});
	it('keeps the middle usable: the queue gives way first, then the sidebar', () => {
		const a = fit({ ...base, w: 1100, sideW: 360, queueW: 560 });
		expect(a.queue).toBe(QUEUE.min);
		expect(a.side).toBe(1100 - MAIN_MIN - QUEUE.min);
		const b = fit({ ...base, w: 900, sideW: 360, queueW: 560 });
		expect(b).toEqual({ side: SIDE.min, queue: QUEUE.min });
		for (const w of [1100, 1300, 1600]) {
			const c = fit({ ...base, w, sideW: 300, queueW: 450 });
			expect(w - c.side - c.queue).toBeGreaterThanOrEqual(MAIN_MIN);
		}
	});
	it('says how far an edge can go', () => {
		expect(sideRoom(1440, 340)).toBe(SIDE.max);
		expect(sideRoom(1100, 340)).toBe(280);
		expect(queueRoom(1100, 216)).toBe(404);
		expect(queueRoom(800, 360)).toBe(QUEUE.min);
	});
});
