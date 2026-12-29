import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Settle, SETTLE_MS } from './settle.svelte';

describe('a question that was just asked', () => {
	beforeEach(() => void vi.useFakeTimers());
	afterEach(() => void vi.useRealTimers());
	const once = { detail: 1 };

	it('isn’t answered by the second click of the double click that asked it', () => {
		const q = new Settle();
		q.begin();
		vi.advanceTimersByTime(120);
		expect(q.answers({ detail: 2 })).toBe(false);
		expect(q.answers(once)).toBe(false); // a new element under the pointer can count from one again
		vi.advanceTimersByTime(SETTLE_MS);
		expect(q.answers({ detail: 2 })).toBe(false); // a slow double click, as Windows can be set to
		expect(q.answers(once)).toBe(true);
	});
	it('is answered by the keyboard too, once it has been there a moment', () => {
		const q = new Settle();
		q.begin();
		expect(q.answers({ detail: 0 })).toBe(false); // Enter held down
		vi.advanceTimersByTime(SETTLE_MS);
		expect(q.answers({ detail: 0 })).toBe(true);
	});
	it('counts from the last time it was asked', () => {
		const q = new Settle();
		q.begin();
		vi.advanceTimersByTime(SETTLE_MS - 10);
		q.begin();
		vi.advanceTimersByTime(20);
		expect(q.ready).toBe(false);
		q.end();
		expect(q.ready).toBe(true);
	});
});
