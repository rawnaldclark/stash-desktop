import { afterEach, describe, expect, it, vi } from 'vitest';
import { base64OfUrl, centerSquare, jpegOfUrl } from './cover-crop';

describe('cover crop', () => {
	it('takes the largest centred square', () => {
		expect(centerSquare(1000, 600)).toEqual([200, 0, 600]);
		expect(centerSquare(600, 1000)).toEqual([0, 200, 600]);
		expect(centerSquare(512, 512)).toEqual([0, 0, 512]);
		expect(centerSquare(1001, 600)).toEqual([200, 0, 600]);
	});

	it('reads the bytes of a JPEG data URL, and nothing else', () => {
		expect(jpegOfUrl('data:image/jpeg;base64,AAAA')).toEqual({ base64: 'AAAA', bytes: 3 });
		expect(jpegOfUrl('data:image/jpeg;base64,AAA=')).toEqual({ base64: 'AAA=', bytes: 2 });
		expect(jpegOfUrl('data:image/jpeg;base64,AA==')).toEqual({ base64: 'AA==', bytes: 1 });
		expect(jpegOfUrl('data:image/png;base64,AAAA')).toBeNull();
		expect(jpegOfUrl('https://x/y.jpg')).toBeNull();
	});

	describe('reading a held cover back (for Undo)', () => {
		afterEach(() => vi.unstubAllGlobals());

		it('gives the bytes at an address as base64', async () => {
			const bytes = new Uint8Array([0xff, 0xd8, 0xff, 0xd9, 1, 2, 3]);
			vi.stubGlobal('fetch', async () => new Response(bytes, { status: 200 }));
			expect(await base64OfUrl('http://x/cover')).toBe(btoa(String.fromCharCode(...bytes)));
		});

		it('rejects when the address does not answer', async () => {
			vi.stubGlobal('fetch', async () => new Response('no', { status: 404 }));
			await expect(base64OfUrl('http://x/cover')).rejects.toThrow();
		});
	});
});
