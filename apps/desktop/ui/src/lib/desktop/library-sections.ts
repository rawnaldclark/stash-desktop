/**
 * Library's sections. The ways to look through the whole library are the chips on the Library page (and Ctrl+1 to
 * Ctrl+6, in this order). The collections (your likes, what you played, your downloads, your
 * YouTube Music library) are each a page of their own, reached from the sidebar's Your library list, as Liked songs is.
 */
export const BROWSE = [
	{ id: 'songs', label: 'Songs' },
	{ id: 'playlists', label: 'Playlists' },
	{ id: 'albums', label: 'Albums' },
	{ id: 'artists', label: 'Artists' },
	{ id: 'genres', label: 'Genres' },
	{ id: 'folders', label: 'Folders' }
] as const;
export type BrowseId = (typeof BROWSE)[number]['id'];

/** The collections, by tab, with the title their page has. */
export const COLLECTIONS = {
	likes: 'Liked songs',
	history: 'History',
	downloads: 'Downloads',
	youtube: 'YouTube Music'
} as const;
export type CollectionId = keyof typeof COLLECTIONS;

export const isBrowse = (tab: string | null | undefined): tab is BrowseId => BROWSE.some((b) => b.id === tab);
export const isCollection = (tab: string | null | undefined): tab is CollectionId => !!tab && Object.prototype.hasOwnProperty.call(COLLECTIONS, tab);

/**
 * Songs no add-on found are a section of Downloads, not a tab of their own. An address that still names the old tab
 * (`/library?tab=notfound&song=7`) is the Downloads address with that section asked for, the rest of it kept; null for any other.
 */
export function legacyNotFound(search: string): string | null {
	const q = new URLSearchParams(search);
	if (q.get('tab') !== 'notfound') return null;
	q.set('tab', 'downloads');
	q.set('section', 'notfound');
	return `/library?${q.toString()}`;
}

/** The section Ctrl+`key` opens ("1" is the first), or null when the key is not one of them. */
export function sectionForKey(key: string): BrowseId | null {
	if (!/^[1-9]$/.test(key)) return null;
	return BROWSE[Number(key) - 1]?.id ?? null;
}

/** The keys that open a section, as the window says them ("Ctrl+1"). */
export function keysFor(id: BrowseId): string {
	return `Ctrl+${BROWSE.findIndex((b) => b.id === id) + 1}`;
}
