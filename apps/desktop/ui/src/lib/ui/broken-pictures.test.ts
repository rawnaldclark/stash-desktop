import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { hideBrokenPictures } from './broken-pictures';

/** A page's element as far as the rule looks at it, and the page that hears of its failed load. */
const el = (over: Partial<HTMLImageElement> = {}) => ({ tagName: 'IMG', alt: '', src: 'http://core/art/1', isConnected: true, ...over }) as HTMLImageElement;
const page = () => {
	const root = new EventTarget();
	return { root, fails: (target: unknown) => root.dispatchEvent(Object.defineProperty(new Event('error'), 'target', { value: target })) };
};

describe('a picture that cannot be loaded', () => {
	beforeEach(() => void vi.useFakeTimers());
	afterEach(() => void vi.useRealTimers());

	it('shows nothing', () => {
		const { root, fails } = page();
		const stop = hideBrokenPictures(root);
		const img = el();
		fails(img);
		vi.runAllTimers();
		expect(img.src).toMatch(/^data:image\/gif/);
		stop();
		const later = el();
		fails(later);
		vi.runAllTimers();
		expect(later.src).toBe('http://core/art/1');
	});

	it('is left alone when its page gave it another address or took it out, when it has words of its own, and when it is no picture', () => {
		const { root, fails } = page();
		hideBrokenPictures(root);
		const retried = el();
		const gone = el();
		const named = el({ alt: 'Photo of Air' });
		const script = el({ tagName: 'SCRIPT' } as Partial<HTMLImageElement>);
		for (const x of [retried, gone, named, script]) fails(x);
		retried.src = 'http://core/art/2';
		(gone as { isConnected: boolean }).isConnected = false;
		vi.runAllTimers();
		expect([retried, gone, named, script].map((x) => x.src)).toEqual(['http://core/art/2', 'http://core/art/1', 'http://core/art/1', 'http://core/art/1']);
	});
});
