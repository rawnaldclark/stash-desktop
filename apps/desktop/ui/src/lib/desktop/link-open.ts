/**
 * When a pasted link opens by itself. A Tidal link opens an album page, so it must arrive whole: a link typed by hand and
 * read at the box's 280 ms pause (`…/album/5899` on the way to `…/album/58990523`) must not open the wrong album.
 *
 * A link arrives whole when it is pasted or dropped into the header box, submitted with Enter, or sent through the Links
 * paste field: those navigate to `/search?q=<link>&open=1`. A typed, debounced search has no `open`.
 */

/** The address of the search page for `q`; `open` says the link in it may be opened at once. */
export function searchUrl(q: string, open = false): string {
	const text = q.trim();
	if (!text) return '/search';
	return `/search?q=${encodeURIComponent(text)}${open ? '&open=1' : ''}`;
}

/** Whether a box's edit brought text in whole (paste or drop) rather than a key at a time. */
export const arrivedWhole = (inputType: string | undefined): boolean => inputType === 'insertFromPaste' || inputType === 'insertFromDrop' || inputType === 'insertFromYank';

/** Whether the search address says its link may open at once. */
export const mayOpen = (params: { get(name: string): string | null }): boolean => params.get('open') === '1';

const TIDAL_HOSTS = new Set(['tidal.com', 'www.tidal.com', 'listen.tidal.com']);

/** What a Tidal link opens, by its address alone (the core reads it for real): an album, a song, or nothing it opens. */
export function tidalLinkKind(text: string): 'album' | 'song' | null {
	let url: URL;
	try {
		url = new URL(text.trim());
	} catch {
		return null;
	}
	if (!TIDAL_HOSTS.has(url.hostname) || url.port || (url.protocol !== 'https:' && url.protocol !== 'http:')) return null;
	let segs = url.pathname.split('/').filter(Boolean);
	if (segs[0] && /^[a-z]{2}(-[a-z]{2})?$/i.test(segs[0])) segs = segs.slice(1);
	if (segs[0] === 'browse') segs = segs.slice(1);
	if (segs[0] === 'album') return 'album';
	if (segs[0] === 'track') return 'song';
	return null;
}

/** The album page for a Tidal link the core opened, marking the song the link named. */
export function openedHref(albumHref: string, track: string | null | undefined): string {
	return track ? `${albumHref}?track=${encodeURIComponent(track)}` : albumHref;
}

/** The song a `?track=` names, as the source writes its ids (Tidal's are `td:<digits>`; a bare number is taken as one). */
export function markedId(sourceId: string, param: string | null): string | null {
	if (!param || sourceId !== 'stash.tidal') return null;
	const p = param.trim();
	if (/^td:[1-9]\d{0,9}$/.test(p)) return p;
	return /^[1-9]\d{0,9}$/.test(p) ? `td:${p}` : null;
}
