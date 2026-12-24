/**
 * Home's sections in the window, in the default order: what the Home page shows and the Home layout sheet lists. Stash runs with
 * streaming or on local files only, and the two Homes have different sections, so each has its own list and its own layout.
 */
export const SECTIONS = [
	{ key: 'pins', name: 'Pinned and recent albums', sub: 'What you pinned to Home, then the albums you played lately.' },
	{ key: 'mixes', name: 'Made for you', sub: 'The mixes Stash makes from what you play.' },
	{ key: 'recent', name: 'Recently played', sub: '' },
	{ key: 'community', name: 'Community', sub: 'Who is live, and what other people posted.' },
	{ key: 'releases', name: 'New releases', sub: 'From the artists you follow.' },
	{ key: 'playlists', name: 'Your playlists', sub: '' },
	{ key: 'jump', name: 'Jump back in', sub: 'Albums you haven’t played in a while.' },
	{ key: 'youtube', name: 'YouTube Music', sub: 'The shelves of its own home page.' }
] as const satisfies readonly Section[];

export const LOCAL_SECTIONS = [
	{ key: 'stats', name: 'Your music', sub: 'How much there is on this computer.' },
	{ key: 'pins', name: 'Pinned and recent albums', sub: 'What you pinned to Home, then the albums you played lately.' },
	{ key: 'added', name: 'Recently added', sub: '' },
	{ key: 'recent', name: 'Recently played', sub: '' },
	{ key: 'most', name: 'Most played', sub: '' },
	{ key: 'genres', name: 'Genres', sub: '' },
	{ key: 'playlists', name: 'Your playlists', sub: '' }
] as const satisfies readonly Section[];

export type Section = { key: string; name: string; sub: string };
export type HomeSection = (typeof SECTIONS)[number]['key'];
export type LocalSection = (typeof LOCAL_SECTIONS)[number]['key'];
