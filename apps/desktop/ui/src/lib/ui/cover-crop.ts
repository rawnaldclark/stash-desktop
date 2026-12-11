/**
 * Custom playlist covers (the web player's `cover-crop.ts`, what the app's PlaylistImageHelper does): the picked image,
 * centre-cropped to a square and scaled to 512 px, as a JPEG at quality 85, the picture a Stash account carries between devices
 * (sync-v1 §12.1: at most 300,000 bytes). Loaded the first time a cover is picked.
 */
export const COVER_PX = 512;
/** A picture the mirror carries is at most this many bytes (the core refuses more). */
export const MAX_COVER_BYTES = 300_000;
const MAX_FILE_BYTES = 40 * 1024 * 1024;
/** Quality 85 first; a rare picture that is still too big (noise at 512 px) is tried at lower ones. */
const QUALITIES = [0.85, 0.75, 0.65, 0.5];

/** The largest centred square of a w x h image: [sx, sy, side]. */
export function centerSquare(w: number, h: number): [number, number, number] {
	const side = Math.min(w, h);
	return [Math.floor((w - side) / 2), Math.floor((h - side) / 2), side];
}

async function decode(file: Blob): Promise<{ src: CanvasImageSource; w: number; h: number; done(): void }> {
	try {
		const b = await createImageBitmap(file, { imageOrientation: 'from-image' });
		return { src: b, w: b.width, h: b.height, done: () => b.close() };
	} catch {
		// Some formats (an SVG) only decode through an <img>.
		const url = URL.createObjectURL(file);
		const img = new Image();
		img.decoding = 'async';
		img.src = url;
		try {
			await img.decode();
		} catch (e) {
			URL.revokeObjectURL(url);
			throw e;
		}
		return { src: img, w: img.naturalWidth, h: img.naturalHeight, done: () => URL.revokeObjectURL(url) };
	}
}

/** The bytes of a `data:image/jpeg;base64,…` URL, as base64 (what the core takes), and how many bytes that is. */
export function jpegOfUrl(url: string): { base64: string; bytes: number } | null {
	const head = 'data:image/jpeg;base64,';
	if (!url.startsWith(head)) return null;
	const base64 = url.slice(head.length);
	const pad = base64.endsWith('==') ? 2 : base64.endsWith('=') ? 1 : 0;
	return { base64, bytes: Math.floor((base64.length * 3) / 4) - pad };
}

/** The bytes at `url` as base64 (what the core takes): a cover held here, read back so a removal can be undone. Rejects when
 *  the address doesn't answer. */
export async function base64OfUrl(url: string): Promise<string> {
	const res = await fetch(url);
	if (!res.ok) throw new Error('not readable');
	const bytes = new Uint8Array(await res.arrayBuffer());
	let binary = '';
	for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
	return btoa(binary);
}

/** Resolves to the cover's JPEG in base64; rejects when the file is not an image this window can read. */
export async function cropCover(file: File): Promise<string> {
	if (!file.type.startsWith('image/') || file.size > MAX_FILE_BYTES) throw new Error('not a usable image');
	const img = await decode(file);
	try {
		if (!img.w || !img.h) throw new Error('empty image');
		const [sx, sy, side] = centerSquare(img.w, img.h);
		const c = document.createElement('canvas');
		c.width = c.height = COVER_PX;
		const ctx = c.getContext('2d');
		if (!ctx) throw new Error('no canvas');
		ctx.imageSmoothingQuality = 'high';
		ctx.fillStyle = '#000';
		ctx.fillRect(0, 0, COVER_PX, COVER_PX); // a transparent PNG gets a dark ground, not JPEG's black-or-garbage
		ctx.drawImage(img.src, sx, sy, side, side, 0, 0, COVER_PX, COVER_PX);
		for (const q of QUALITIES) {
			const jpeg = jpegOfUrl(c.toDataURL('image/jpeg', q));
			if (jpeg && jpeg.bytes <= MAX_COVER_BYTES) return jpeg.base64;
		}
		throw new Error('too big');
	} finally {
		img.done();
	}
}
