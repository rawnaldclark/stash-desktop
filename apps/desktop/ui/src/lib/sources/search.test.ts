import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { inTime } from './search';

describe('inTime (a source that can only add to a search)', () => {
	beforeEach(() => vi.useFakeTimers());
	afterEach(() => vi.useRealTimers());

	/** An ask that answers `value` after `ms`, or rejects when its signal lets it go. */
	const slow = <T>(value: T, ms: number) => {
		const seen: { signal?: AbortSignal } = {};
		const ask = (signal: AbortSignal) => {
			seen.signal = signal;
			return new Promise<T>((resolve, reject) => {
				const t = setTimeout(() => resolve(value), ms);
				signal.addEventListener('abort', () => {
					clearTimeout(t);
					reject(new DOMException('let go', 'AbortError'));
				});
			});
		};
		return { ask, seen };
	};

	it('gives the answer that comes in time', async () => {
		const { ask, seen } = slow(['album'], 1_000);
		const got = inTime(ask, 3_000, [] as string[]);
		await vi.advanceTimersByTimeAsync(1_000);
		await expect(got).resolves.toEqual(['album']);
		expect(seen.signal?.aborted).toBe(false);
	});
	it('gives what it has instead when the answer is late, and lets the ask go', async () => {
		const { ask, seen } = slow(['album'], 5_000);
		const got = inTime(ask, 3_000, [] as string[]);
		await vi.advanceTimersByTimeAsync(3_000);
		await expect(got).resolves.toEqual([]);
		expect(seen.signal?.aborted).toBe(true);
	});
	it('gives what it has instead when the ask fails, at once or later', async () => {
		await expect(inTime(() => Promise.reject(new Error('502')), 3_000, 'none')).resolves.toBe('none');
		await expect(
			inTime(
				() => {
					throw new Error('thrown');
				},
				3_000,
				'none'
			)
		).resolves.toBe('none');
	});
	it('lets the ask go with the search it is part of', async () => {
		const outer = new AbortController();
		const { ask, seen } = slow('x', 5_000);
		const got = inTime(ask, 3_000, 'none', outer.signal);
		outer.abort();
		await expect(got).resolves.toBe('none');
		expect(seen.signal?.aborted).toBe(true);
		// A search already let go asks nothing.
		const late = slow('y', 10);
		await expect(inTime(late.ask, 3_000, 'none', outer.signal)).resolves.toBe('none');
		expect(late.seen.signal).toBeUndefined();
	});
});
