/** One see-through pixel. */
const NOTHING = 'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7';

/**
 * A decorative picture (`alt=""`) that can't be loaded shows nothing, so the colour behind it is seen. The window on Windows
 * does that by itself; on Mac and Linux it draws a "broken picture" sign in its place. `error` doesn't bubble, so it is caught
 * on its way down, once for every picture there is. One whose own page does something about it (another address, a placeholder)
 * is left to it. Answers how to stop.
 */
export function hideBrokenPictures(root: EventTarget): () => void {
	const failed = (e: Event) => {
		const img = e.target as HTMLImageElement | null;
		if (img?.tagName !== 'IMG' || img.alt) return;
		const src = img.src;
		setTimeout(() => {
			if (img.isConnected && img.src === src) img.src = NOTHING;
		});
	};
	root.addEventListener('error', failed, { capture: true });
	return () => root.removeEventListener('error', failed, { capture: true });
}
