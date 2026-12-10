import { describe, expect, it } from 'vitest';
import type { HistoryEntry, LibraryItem } from '../api';
import {
	arrange,
	artistsAdded,
	currentKey,
	DEFAULT_PREFS,
	densityAt,
	folderEntry,
	gridCols,
	lastPlayed,
	matches,
	parsePrefs,
	passes,
	playsOf,
	pressChip,
	rowOf,
	serializePrefs,
	serviceMix,
	shutFolderOf,
	sorter,
	stepTo,
	subLine,
	upToRows,
	type Entry,
	type Node,
	type Source
} from './side-library';

const e = (key: string, o: Partial<Entry<null>> = {}): Entry<null> => ({ key, kind: 'playlist', name: key, of: null, ...o });
const names = (ns: Node<null>[]) => ns.map((n) => n.entry.name + (n.children ? `[${n.open ? n.children.map((c) => c.name).join(',') : 'shut'}]` : ''));
const item = (key: string, o: Partial<LibraryItem> = {}): LibraryItem => ({ key, title: key, artist: 'A', refs: {}, addedAt: 0, ...o }) as LibraryItem;
const songsWord = (n: number) => `${n} ${n === 1 ? 'song' : 'songs'}`;

describe('choices', () => {
	it('reads what was stored, or the defaults', () => {
		expect(parsePrefs(null)).toEqual(DEFAULT_PREFS);
		expect(parsePrefs('nonsense')).toEqual(DEFAULT_PREFS);
		expect(parsePrefs('[1]')).toEqual(DEFAULT_PREFS);
		expect(parsePrefs('{"chip":"albums","sort":"az","density":"grid"}')).toEqual({ chip: 'albums', sort: 'az', density: 'grid' });
		expect(parsePrefs('{"chip":"songs","sort":"loud","density":"huge"}')).toEqual(DEFAULT_PREFS);
	});
	it('writes what it reads back', () => {
		const p = { chip: 'mixes', sort: 'songs', density: 'compact' } as const;
		expect(parsePrefs(serializePrefs(p))).toEqual(p);
		expect(parsePrefs(serializePrefs({ ...p, chip: null }))).toEqual({ ...p, chip: null });
	});
	it('presses a chip on, and the one on off', () => {
		expect(pressChip(null, 'albums')).toBe('albums');
		expect(pressChip('albums', 'mixes')).toBe('mixes');
		expect(pressChip('albums', 'albums')).toBeNull();
	});
});

describe('widths', () => {
	it('has a grid of two at 260, three at 360, none at 180', () => {
		expect(gridCols(180)).toBe(0);
		expect(gridCols(219)).toBe(0);
		expect(gridCols(220)).toBe(2);
		expect(gridCols(260)).toBe(2);
		expect(gridCols(319)).toBe(2);
		expect(gridCols(320)).toBe(3);
		expect(gridCols(360)).toBe(3);
	});
	it('draws Grid as a list where it has no room', () => {
		expect(densityAt('grid', 180)).toBe('list');
		expect(densityAt('grid', 260)).toBe('grid');
		expect(densityAt('compact', 180)).toBe('compact');
	});
});

describe('plays', () => {
	const lib = (key: string, album: string, artist: string) => item(key, { albumRefs: { library: album }, artistRefs: { library: artist } });
	const h: HistoryEntry[] = [
		{ item: lib('s1', '10', '5'), playedAt: 300 },
		{ item: lib('s2', '11', '5'), playedAt: 200, origin: 'Phone' },
		{ item: lib('s1', '10', '5'), playedAt: 100 },
		{ item: lib('s3', '12', '6'), playedAt: 50 }
	];
	const p = playsOf(h);
	it("keeps each song's, album's and artist's last play on this computer", () => {
		expect(p.songs.get('s1')).toBe(300);
		expect(p.songs.has('s2')).toBe(false);
		expect(p.albums.get('album:library/10')).toBe(300);
		expect(p.albums.has('album:library/11')).toBe(false);
		expect(p.artists.get('artist:library/5')).toBe(300);
		expect(p.artists.get('artist:library/6')).toBe(50);
	});
	it("knows a list's last play from its songs, or does not", () => {
		expect(lastPlayed([item('s3'), item('s1')], p.songs)).toBe(300);
		expect(lastPlayed([item('s9')], p.songs)).toBeUndefined();
		expect(lastPlayed([], p.songs)).toBeUndefined();
	});
	it("dates an artist by their newest album", () => {
		const m = artistsAdded([{ artist_id: 1, added_ms: 5 }, { artist_id: 1, added_ms: 9 }, { artist_id: 2, added_ms: 3 }]);
		expect(m.get(1)).toBe(9);
		expect(m.get(2)).toBe(3);
		expect(m.has(3)).toBe(false);
	});
	it('dates a folder by its playlists, and counts their songs', () => {
		const f = folderEntry('folder:1', 'F', [e('a', { played: 5, added: 1, songs: 3 }), e('b', { added: 7, songs: 4 })], null);
		expect(f).toMatchObject({ kind: 'folder', played: 5, added: 7, songs: 7 });
		expect(folderEntry('folder:2', 'Empty', [], null)).toMatchObject({ played: undefined, added: undefined, songs: 0 });
	});
});

describe('mixes a service made', () => {
	it("knows Stash's, Spotify's made-for-you and YouTube Music's mixes by their ids", () => {
		expect(serviceMix('stash-mix-daily-discover')).toBe(true);
		expect(serviceMix('spotify-37i9dQZF1EIZq8KF8BmeZ7')).toBe(true); // a Mix
		expect(serviceMix('spotify-37i9dQZF1E4nQc7bO1rhMw')).toBe(true); // a Radio
		expect(serviceMix('spotify-37i9dQZEVXcUnKrYdvgYqc')).toBe(true); // Discover Weekly
		expect(serviceMix('spotify-37i9dQZF1F0sijgNaJdgit')).toBe(true); // Your Top Songs
		expect(serviceMix('youtube-RDTMAK5uy_n_5IN6hzAOwdCnM8D8rzrs3vDl12UcZpA')).toBe(true);
	});
	it('leaves editors\' lists, albums, your own and the unknown as playlists', () => {
		expect(serviceMix('spotify-37i9dQZF1DXd0ZFXhY0CRF')).toBe(false); // Women of Rock
		expect(serviceMix('spotify-2mX8soIDWhQlBgLqFU6bZ1')).toBe(false);
		expect(serviceMix('spotify-album-1KVGLuPtrMrLlyy4Je6df7')).toBe(false);
		expect(serviceMix('youtube-MPREb_HZtxBy8FIWw')).toBe(false);
		expect(serviceMix('soundcloud-h93ea9877b3da564c2d065345401c53d4')).toBe(false);
		expect(serviceMix('custom_dbb5ddab')).toBe(false);
		expect(serviceMix(undefined)).toBe(false);
		expect(serviceMix('')).toBe(false);
	});
});

describe('chips and search', () => {
	it('lets each kind through its chip', () => {
		expect(passes({ kind: 'liked' }, 'playlists')).toBe(true);
		expect(passes({ kind: 'folder' }, 'playlists')).toBe(true);
		expect(passes({ kind: 'mix' }, 'playlists')).toBe(false);
		expect(passes({ kind: 'mix' }, 'mixes')).toBe(true);
		expect(passes({ kind: 'album' }, 'albums')).toBe(true);
		expect(passes({ kind: 'artist' }, 'albums')).toBe(false);
		expect(passes({ kind: 'playlist', kept: true }, 'downloaded')).toBe(true);
		expect(passes({ kind: 'liked', kept: false }, 'downloaded')).toBe(false);
		expect(passes({ kind: 'album' }, null)).toBe(true);
	});
	it('matches a name or an album artist, accents and case aside', () => {
		expect(matches({ name: 'Mazzy Star Radio' }, 'mazzy')).toBe(true);
		expect(matches({ name: 'She Hangs Brightly', by: 'Mazzy Star' }, 'MAZZY')).toBe(true);
		expect(matches({ name: 'Café' }, 'cafe')).toBe(true);
		expect(matches({ name: 'In Via' }, 'mazzy')).toBe(false);
		expect(matches({ name: 'Anything' }, '  ')).toBe(true);
	});
});

describe('sorts', () => {
	const a = e('a', { name: 'Bravo', played: 10, added: 1, songs: 5 });
	const b = e('b', { name: 'alpha', added: 9, songs: 50 });
	const c = e('c', { name: 'Charlie', played: 20, added: 5 });
	const d = e('d', { name: 'delta' });
	const by = (s: Parameters<typeof sorter>[0]) => [a, b, c, d].sort(sorter(s)).map((x) => x.name);
	it('Recents: played first, newest first; then the rest by when added; never-known last', () => {
		expect(by('recents')).toEqual(['Charlie', 'Bravo', 'alpha', 'delta']);
	});
	it('Recently added: newest first, unknown last by name', () => {
		expect(by('added')).toEqual(['alpha', 'Charlie', 'Bravo', 'delta']);
	});
	it('A–Z: by name, case aside, numbers as numbers', () => {
		expect(by('az')).toEqual(['alpha', 'Bravo', 'Charlie', 'delta']);
		expect([e('x', { name: 'Mix 10' }), e('y', { name: 'Mix 9' })].sort(sorter('az')).map((x) => x.name)).toEqual(['Mix 9', 'Mix 10']);
	});
	it('Most songs: longest first, unknown last', () => {
		expect(by('songs')).toEqual(['alpha', 'Bravo', 'Charlie', 'delta']);
	});
});

describe('arrange', () => {
	const liked = e('liked', { kind: 'liked', name: 'Liked songs', kept: true });
	const src = (): Source<null> => ({
		liked,
		pins: [e('playlist:2', { name: 'Pinned list', played: 1 }), e('album:library/9', { kind: 'album', name: 'Pinned album', by: 'Band' })],
		items: [
			e('playlist:1', { name: 'Zed', played: 50 }),
			e('playlist:2', { name: 'Pinned list', played: 1 }),
			e('playlist:3', { name: 'In folder', folder: 7, played: 90 }),
			e('playlist:4', { name: 'Mix in folder', kind: 'mix', folder: 7 }),
			e('playlist:5', { name: 'Kept mix', kind: 'mix', kept: true, played: 10 }),
			e('album:library/9', { kind: 'album', name: 'Pinned album', by: 'Band' }),
			e('album:library/8', { kind: 'album', name: 'Other album', by: 'Mazzy Star', played: 99 }),
			e('artist:library/3', { kind: 'artist', name: 'Mazzy Star' })
		],
		folders: [{ entry: e('folder:7', { kind: 'folder', name: 'Late night', played: 90 }), open: true }]
	});
	it('puts Liked songs, then the pins, then the rest sorted; folders hold their playlists; no albums with no chip', () => {
		expect(names(arrange(src(), { chip: null, sort: 'recents', q: '' }))).toEqual(['Liked songs', 'Pinned list', 'Pinned album', 'Late night[In folder,Mix in folder]', 'Zed', 'Kept mix']);
	});
	it('keeps a shut folder shut', () => {
		const s = src();
		s.folders[0].open = false;
		const ns = arrange(s, { chip: null, sort: 'az', q: '' });
		expect(names(ns)).toEqual(['Liked songs', 'Pinned list', 'Pinned album', 'Kept mix', 'Late night[shut]', 'Zed']);
		expect(rowOf(ns, 'playlist:3')).toBe(-1);
		expect(shutFolderOf(ns, 'playlist:3')).toBe('folder:7');
		expect(shutFolderOf(ns, 'playlist:1')).toBeNull();
	});
	it('Playlists: playlists and folders (with their playlists only) and Liked songs', () => {
		expect(names(arrange(src(), { chip: 'playlists', sort: 'az', q: '' }))).toEqual(['Liked songs', 'Pinned list', 'Late night[In folder]', 'Zed']);
	});
	it('Mixes: every mix on its own, those in folders too', () => {
		expect(names(arrange(src(), { chip: 'mixes', sort: 'az', q: '' }))).toEqual(['Kept mix', 'Mix in folder']);
	});
	it('Albums: the pinned ones first, then the rest', () => {
		expect(names(arrange(src(), { chip: 'albums', sort: 'recents', q: '' }))).toEqual(['Pinned album', 'Other album']);
	});
	it('Downloaded: what is kept, Liked songs too', () => {
		expect(names(arrange(src(), { chip: 'downloaded', sort: 'az', q: '' }))).toEqual(['Liked songs', 'Kept mix']);
	});
	it('a search looks through everything, albums and artists too, flat', () => {
		expect(names(arrange(src(), { chip: null, sort: 'az', q: 'mazzy' }))).toEqual(['Mazzy Star', 'Other album']);
		expect(names(arrange(src(), { chip: null, sort: 'az', q: 'folder' }))).toEqual(['In folder', 'Mix in folder']);
		expect(names(arrange(src(), { chip: 'artists', sort: 'az', q: 'mazzy' }))).toEqual(['Mazzy Star']);
	});
	it('a search that names a folder lists the folder, its playlists in it only', () => {
		const s = src();
		s.folders[0].entry.name = 'Folder of things';
		expect(names(arrange(s, { chip: null, sort: 'az', q: 'folder' }))).toEqual(['Folder of things[In folder,Mix in folder]']);
	});
	it('a playlist whose folder is gone is on its own', () => {
		const s = src();
		s.folders = [];
		expect(names(arrange(s, { chip: 'playlists', sort: 'az', q: '' }))).toEqual(['Liked songs', 'Pinned list', 'In folder', 'Zed']);
	});
});

describe('drawn a part at a time', () => {
	const ns: Node<null>[] = [
		{ entry: e('a') },
		{ entry: e('f', { kind: 'folder' }), open: true, children: [e('f1'), e('f2'), e('f3')] },
		{ entry: e('b') },
		{ entry: e('g', { kind: 'folder' }), open: false, children: [e('g1')] }
	];
	it('counts the rows of open folders', () => {
		expect(upToRows(ns, 1).map((n) => n.entry.key)).toEqual(['a']);
		expect(upToRows(ns, 4).map((n) => n.entry.key)).toEqual(['a']);
		expect(upToRows(ns, 5).map((n) => n.entry.key)).toEqual(['a', 'f']);
		expect(upToRows(ns, 100).length).toBe(4);
		expect(upToRows([ns[1]], 1).length).toBe(1);
	});
	it('finds the row of a key', () => {
		expect(rowOf(ns, 'a')).toBe(0);
		expect(rowOf(ns, 'f2')).toBe(3);
		expect(rowOf(ns, 'b')).toBe(5);
		expect(rowOf(ns, 'g1')).toBe(-1);
		expect(rowOf(ns, 'nope')).toBe(-1);
	});
});

describe('the page on show', () => {
	it('names playlists, mixes, albums, artists, the likes and a folder', () => {
		expect(currentKey('/playlist/12', '')).toBe('playlist:12');
		expect(currentKey('/mix/daily', '')).toBe('mix:daily');
		expect(currentKey('/album/library/34', '')).toBe('album:library/34');
		expect(currentKey('/artist/library/5', '')).toBe('artist:library/5');
		expect(currentKey('/album/youtube/MPREb%2Fx', '')).toBe('album:youtube/MPREb/x');
		expect(currentKey('/library', '?tab=likes')).toBe('liked');
		expect(currentKey('/library', '?tab=playlists&folder=3')).toBe('folder:3');
		expect(currentKey('/library', '?tab=albums')).toBe('');
		expect(currentKey('/', '')).toBe('');
	});
});

describe('the line under a name', () => {
	it('says what each thing is', () => {
		expect(subLine({ kind: 'playlist', songs: 111 }, songsWord)).toEqual({ word: 'Playlist', text: '111 songs' });
		expect(subLine({ kind: 'playlist', word: 'Smart playlist', songs: 1 }, songsWord)).toEqual({ word: 'Smart playlist', text: '1 song' });
		expect(subLine({ kind: 'mix', songs: 40 }, songsWord)).toEqual({ word: 'Mix', text: '40 songs' });
		expect(subLine({ kind: 'album', by: 'Radiohead' }, songsWord)).toEqual({ word: 'Album', text: 'Radiohead' });
		expect(subLine({ kind: 'artist' }, songsWord)).toEqual({ word: null, text: 'Artist' });
		expect(subLine({ kind: 'liked', songs: 1284 }, songsWord)).toEqual({ word: null, text: '1284 songs' });
	});
});

describe('arrow keys', () => {
	const row = (top: number, left = 0, width = 200) => ({ left, top, width, height: 52 });
	const list = [row(0), row(54), row(108)];
	const grid = [row(0, 0, 100), row(0, 110, 100), row(150, 0, 100), row(150, 110, 100), row(300, 0, 210), row(360, 0, 100)];
	it('walks a list', () => {
		expect(stepTo(list, 0, 'ArrowDown')).toBe(1);
		expect(stepTo(list, 2, 'ArrowDown')).toBe(-1);
		expect(stepTo(list, 1, 'ArrowUp')).toBe(0);
		expect(stepTo(list, 0, 'ArrowUp')).toBe(-1);
		expect(stepTo(list, 1, 'Home')).toBe(0);
		expect(stepTo(list, 0, 'End')).toBe(2);
		expect(stepTo([], 0, 'ArrowDown')).toBe(-1);
	});
	it('keeps the column in a grid, and reaches a full-width row', () => {
		expect(stepTo(grid, 1, 'ArrowDown')).toBe(3);
		expect(stepTo(grid, 3, 'ArrowUp')).toBe(1);
		expect(stepTo(grid, 3, 'ArrowDown')).toBe(4);
		expect(stepTo(grid, 4, 'ArrowDown')).toBe(5);
		expect(stepTo(grid, 0, 'ArrowRight')).toBe(1);
		expect(stepTo(grid, 0, 'ArrowLeft')).toBe(-1);
		expect(stepTo(grid, 5, 'ArrowRight')).toBe(-1);
	});
});
