import { describe, expect, it } from 'vitest';
import { centerSquare, jpegOfUrl } from './cover-crop';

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
});
