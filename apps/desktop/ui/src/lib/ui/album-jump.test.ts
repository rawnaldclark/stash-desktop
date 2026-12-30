import { describe, expect, it, vi } from 'vitest';
import { albumPage, albumQuery, type AlbumSong, type AlbumsFound } from './album-jump';

type Al = { id: string; title: string; artist: string; songs: (string | { title: string; artist?: string; isrc?: string })[] };
const al = (id: string, title: string, artist: string, ...songs: Al['songs']): Al => ({ id, title, artist, songs });
const found = (title: string, artist: string, album?: string, id?: string, more: Partial<AlbumSong> = {}) => ({ title, artist, album, ...more, page: id ? { sourceId: 'youtube', id } : null });

/** A catalogue that answers every search with all it has, or only the searches `only` lets through; `asked` and `opened` say what was done. */
function catalogue(albums: Al[], songs: AlbumsFound['songs'] = [], only: (q: string) => boolean = () => true) {
	const asked: string[] = [];
	const opened: string[] = [];
	return {
		asked,
		opened,
		search: async (q: string): Promise<AlbumsFound> => {
			asked.push(q);
			return only(q) ? { albums: albums.map(({ id, title, artist }) => ({ sourceId: 'youtube', id, title, artist })), songs } : { albums: [], songs: [] };
		},
		songsOn: async (page: { id: string }) => {
			opened.push(page.id);
			const a = albums.find((x) => x.id === page.id);
			if (!a) throw new Error('not found');
			return a.songs.map((s) => (typeof s === 'string' ? { title: s } : s));
		}
	};
}
const to = async (song: AlbumSong, c: ReturnType<typeof catalogue>) => (await albumPage(song, c))?.id ?? null;
/** Songs of a long album that aren't the one asked for. */
const others = ['One', 'Two', 'Three', 'Four'];

describe('go to album, for a song that doesn’t know its album’s page', () => {
	it('finds the album of that name by that artist that has the song, whatever its case or accents, with one search', async () => {
		const c = catalogue([al('A1', 'Lilac Hours', 'Somebody Else', 'Ocean Tide'), al('A2', 'Lílac HOURS', 'Paper Moons', 'Ocean Tide')]);
		expect(await albumPage({ title: 'Ocean Tide', artist: 'Paper Moons', album: 'Lilac Hours' }, c)).toEqual({ sourceId: 'youtube', id: 'A2' });
		expect(c.asked).toEqual(['Paper Moons Lilac Hours']);
		expect(c.opened).toEqual(['A2']); // somebody else's isn't even looked at
	});

	it('takes the edition asked for by name before another, and another edition only when the song is on it', async () => {
		const c = catalogue([al('A1', 'Lilac Hours', 'Paper Moons', 'x', ...others), al('A2', 'Lilac Hours (Deluxe Edition)', 'Paper Moons', 'x', 'Extra', ...others)]);
		const s = { title: 'x', artist: 'Paper Moons' };
		expect(await to({ ...s, album: 'Lilac Hours (Deluxe Edition)' }, c)).toBe('A2');
		expect(await to({ ...s, album: 'Lilac Hours' }, c)).toBe('A1');
		expect(await to({ ...s, album: 'Lilac Hours - Single' }, c)).toBe('A1');
		expect(await to({ ...s, album: 'Lilac Hours [2011 Remaster] (Bonus Track Version)' }, c)).toBe('A1');
		expect(await to({ ...s, title: 'Extra', album: 'Lilac Hours (Disc 2)' }, c)).toBe('A2');
	});

	it('never opens another album whose name only looks like it', async () => {
		const not = async (title: string, artist: string, album: string, ...has: Al[]) => expect(await to({ title, artist, album }, catalogue(has)), `${artist}, ${album}`).toBeNull();
		await not('Radio Ga Ga', 'Queen', 'Greatest Hits', al('A1', 'Greatest Hits', 'Various Artists', { title: 'Hey Now', artist: 'The Cuts' }, ...others));
		await not('Shivers', 'Ed Sheeran', '=', al('A2', '+', 'Ed Sheeran', 'The A Team', ...others));
		await not('Radio Ga Ga', 'Queen', 'Greatest Hits (Volume 2)', al('A3', 'Greatest Hits (Volume 1)', 'Queen', 'Radio Ga Ga', ...others), al('A4', 'Greatest Hits', 'Queen', 'Radio Ga Ga', ...others));
		await not('Buddy Holly', 'Weezer', 'Weezer (Blue Album)', al('A5', 'Weezer (Green Album)', 'Weezer', 'Hash Pipe', ...others));
		await not('Lithium', 'Nirvana', 'Nevermind (Live)', al('A6', 'Nevermind', 'Nirvana', 'Lithium', ...others));
		await not('Lemon Tree', 'Peter, Paul & Mary', 'Live', al('A7', 'Live', 'Peter, Bjorn & John', 'Lemon Tree', ...others));
		await not('September', 'Earth, Wind & Fire', 'The Best Of', al('A8', 'The Best Of', 'Earth', 'Tallahassee', ...others));
		await not('x', 'Paper Moons', '1989', al('A9', "1989 (Taylor's Version)", 'Paper Moons', 'x', ...others));
	});

	it('an album named with a sign and an edition is never another sign’s', async () => {
		const c = catalogue([al('A1', '- (Deluxe)', 'Paper Moons', ...others), al('A2', '÷ (Deluxe)', 'Paper Moons', ...others)]);
		// the song is on neither (written otherwise there): the album of that very name, not one of two alike
		expect(await to({ title: 'x', artist: 'Paper Moons', album: '÷ [Deluxe]' }, c)).toBe('A2');
	});

	it('an album whose name is only signs is found by its signs', async () => {
		const c = catalogue([al('A1', '+', 'Ed Sheeran', 'The A Team', ...others), al('A2', '=', 'Ed Sheeran', 'Shivers', ...others), al('A3', '÷ (Deluxe)', 'Ed Sheeran', 'Perfect', ...others)]);
		expect(await to({ title: 'Shivers', artist: 'Ed Sheeran', album: '=' }, c)).toBe('A2');
		expect(await to({ title: 'Perfect', artist: 'Ed Sheeran', album: '÷' }, c)).toBe('A3');
		expect(await to({ title: 'Heart', artist: '!!!', album: 'Louden' }, catalogue([al('B1', 'Louden', '???', 'Heart'), al('B2', 'Louden', '!!!', 'Heart')]))).toBe('B2');
	});

	it('a band whose name reads like a list is asked for whole, and "&", "and" and commas are one spelling', async () => {
		for (const artist of ['Simon & Garfunkel', 'Simon and Garfunkel']) {
			const c = catalogue([al('A1', 'Bookends', 'Simon', 'America', ...others), al('A2', 'Bookends', 'Simon & Garfunkel', 'America', ...others)], [], (q) => /garfunkel/i.test(q));
			expect(await to({ title: 'America', artist, album: 'Bookends' }, c)).toBe('A2');
			expect(c.asked).toEqual([`${artist} Bookends`]);
		}
		const fire = catalogue([al('A3', 'I Am', 'Earth', 'September', ...others), al('A4', 'I Am', 'Earth, Wind & Fire', 'September', ...others)]);
		expect(await to({ title: 'September', artist: 'Earth, Wind & Fire', album: 'I Am' }, fire)).toBe('A4');
		expect(albumQuery({ title: 'September', artist: 'Earth, Wind & Fire', album: 'I Am' })).toBe('Earth, Wind & Fire I Am');
	});

	it('a song by several goes to the first one’s album, when the song is on it', async () => {
		const s = { title: 'Ocean Tide', artist: 'Paper Moons, Coral Choir', album: 'Lilac Hours' };
		const c = catalogue([al('A1', 'Lilac Hours', 'Paper Moons', 'Ocean Tide', ...others)], [], (q) => !q.includes('Coral'));
		expect(await to(s, c)).toBe('A1');
		expect(c.asked).toEqual(['Paper Moons, Coral Choir Lilac Hours', 'Paper Moons Lilac Hours']);
		expect(await to(s, catalogue([al('A1', 'Lilac Hours', 'Paper Moons', ...others)]))).toBeNull();
		// a guest is no part of the name
		const guest = catalogue([al('A2', 'Lilac Hours', 'Paper Moons', 'Harbor', ...others)]);
		expect(await to({ title: 'Harbor', artist: 'Paper Moons feat. Coral Choir', album: 'Lilac Hours' }, guest)).toBe('A2');
		expect(guest.asked).toEqual(['Paper Moons Lilac Hours']);
	});

	it('of several albums of one name, the one with the song; with the song on none, the only one, but never its single', async () => {
		const c = catalogue([al('A1', 'Weezer', 'Weezer', 'Hash Pipe', ...others), al('A2', 'Weezer', 'Weezer', 'Buddy Holly', ...others)]);
		expect(await to({ title: 'Buddy Holly', artist: 'Weezer', album: 'Weezer' }, c)).toBe('A2');
		expect(await to({ title: 'Pork and Beans', artist: 'Weezer', album: 'Weezer' }, c)).toBeNull();
		// an artist may have several albums of their own name: one without the song is another one
		expect(await to({ title: 'Buddy Holly', artist: 'Weezer', album: 'Weezer' }, catalogue([al('A1', 'Weezer', 'Weezer', 'Hash Pipe', ...others)]))).toBeNull();
		const s = { title: 'Tide, Pt. 2', artist: 'Paper Moons', album: 'Lilac Hours' };
		const single = al('A3', 'Lilac Hours', 'Paper Moons', 'Lilac Hours');
		expect(await to(s, catalogue([single]))).toBeNull();
		expect(await to(s, catalogue([single, al('A4', 'Lilac Hours', 'Paper Moons', 'Tide (Part 2)', ...others)]))).toBe('A4');
		// its page doesn't answer: the album of that name by that artist is still the one the song names
		expect(await to(s, { ...catalogue([al('A5', 'Lilac Hours', 'Paper Moons')]), songsOn: async () => Promise.reject(new Error('busy')) })).toBe('A5');
	});

	it('an album the library has a few songs of, but not this one: the catalogue’s page of it', async () => {
		const c = catalogue([al('L1', 'Lilac Hours', 'Paper Moons', 'One', 'Two'), al('A1', 'Lilac Hours', 'Paper Moons', 'x', ...others)]);
		const search = async (q: string) => {
			const r = await c.search(q);
			return { ...r, albums: r.albums.map((a) => (a.id === 'L1' ? { ...a, sourceId: 'library' } : a)) };
		};
		const s = { title: 'x', artist: 'Paper Moons', album: 'Lilac Hours' };
		expect(await albumPage(s, { ...c, search })).toEqual({ sourceId: 'youtube', id: 'A1' });
		// the title is written otherwise there: still that page, never the library's three songs, which might be a single's
		expect(await albumPage({ ...s, title: 'y' }, { ...c, search })).toEqual({ sourceId: 'youtube', id: 'A1' });
		// most of the album is in the library: its own copy, as before
		const most = catalogue([al('L1', 'Lilac Hours', 'Paper Moons', ...others), al('A1', 'Lilac Hours', 'Paper Moons', 'x', ...others)]);
		const mine = async (q: string) => ({ ...(await most.search(q)), albums: (await most.search(q)).albums.map((a) => (a.id === 'L1' ? { ...a, sourceId: 'library' } : a)) });
		expect(await albumPage({ ...s, title: 'y' }, { ...most, search: mine })).toEqual({ sourceId: 'library', id: 'L1' });
		expect(await albumPage(s, { ...most, search: mine })).toEqual({ sourceId: 'youtube', id: 'A1' });
	});

	it('takes a compilation only when this artist’s song is on it', async () => {
		const c = catalogue([al('A1', 'Summer Nights', 'Various Artists', { title: 'x', artist: 'Tribute Band' }), al('A2', 'Summer Nights', 'Various Artists', { title: 'x', artist: 'Paper Moons' })]);
		expect(await to({ title: 'x', artist: 'Paper Moons', album: 'Summer Nights' }, c)).toBe('A2');
		expect(await to({ title: 'y', artist: 'Paper Moons', album: 'Summer Nights' }, c)).toBeNull();
	});

	it('the song itself says where its album is when the albums don’t', async () => {
		const c = catalogue([], [found('x', 'Somebody Else', 'Lilac Hours', 'A9'), found('x', 'Paper Moons', 'Other', 'A8'), found('x (2011 Remaster)', 'Paper Moons', 'Lilac Hours', 'A3')]);
		expect(await to({ title: 'x', artist: 'Paper Moons', album: 'Lilac Hours' }, c)).toBe('A3');
	});

	it('a song that names no album goes to the album that very song is on', async () => {
		const c = catalogue([al('A1', 'Ocean Tide', 'Tribute Band', 'Ocean Tide')], [found('Ocean Tide (Live)', 'Paper Moons', 'Live', 'A4'), found('Ocean Tide', 'Paper Moons', 'Lilac Hours'), found('Ocean Tide', 'Paper Moons', 'Lilac Hours', 'A5')]);
		expect(await to({ title: 'Ocean Tide', artist: 'Paper Moons' }, c)).toBe('A5');
		expect(c.asked).toEqual(['Paper Moons Ocean Tide']);
		// credited to a part of the act: only a song that is as long is the same one
		const part = (durationMs?: number) => catalogue([], [found('September', 'Earth', 'Dust', 'A6', { durationMs })]);
		const s = { title: 'September', artist: 'Earth, Wind & Fire', durationMs: 215_000 };
		expect(await to(s, part(214_000))).toBe('A6');
		expect(await to(s, part(301_000))).toBeNull();
		expect(await to(s, part())).toBeNull();
	});

	it('a song that names no album, found with its album’s name but no page: the album of that name', async () => {
		const songs = [found('Ocean Tide', 'Paper Moons'), found('Ocean Tide', 'Tribute Band', 'Karaoke'), found('Ocean Tide', 'Paper Moons', 'Lilac Hours')];
		const s = { title: 'Ocean Tide', artist: 'Paper Moons' };
		const both = [al('A1', 'Lilac Hours', 'Tribute Band', 'Ocean Tide'), al('A2', 'Lilac Hours', 'Paper Moons', 'Ocean Tide')];
		const two = { ...catalogue(both), search: vi.fn(async (q: string) => (q.endsWith('Lilac Hours') ? catalogue(both).search(q) : { albums: [], songs })) };
		expect(await to(s, two)).toBe('A2');
		expect(two.search.mock.calls).toEqual([['Paper Moons Ocean Tide'], ['Paper Moons Lilac Hours']]);
		// the first answer has the album already: one search
		const once = catalogue([al('A3', 'Lilac Hours', 'Paper Moons', 'Ocean Tide')], songs);
		expect(await to(s, once)).toBe('A3');
		expect(once.asked).toHaveLength(1);
		// no page of that album anywhere, or only another song of the artist's was found: the words are searched for
		expect(await to(s, catalogue([al('A4', 'Other Hours', 'Paper Moons', 'Ocean Tide')], songs))).toBeNull();
		expect(await to(s, catalogue([al('A5', 'Lilac Hours', 'Paper Moons', 'River Tide')], [found('River Tide', 'Paper Moons', 'Lilac Hours')]))).toBeNull();
	});

	it('never goes to another album than the one the song names', async () => {
		const c = catalogue([al('A1', 'Greatest Hits', 'Paper Moons', 'Ocean Tide', ...others)], [found('Ocean Tide', 'Paper Moons', 'Greatest Hits', 'A1')]);
		expect(await to({ title: 'Ocean Tide', artist: 'Paper Moons', album: 'Lilac Hours' }, c)).toBeNull();
	});

	it('nothing found, a search that fails, no words, or no answer in time: null (the caller searches for the words)', async () => {
		const s = { title: 'Ocean Tide', artist: 'Paper Moons, Coral Choir', album: 'Lilac Hours' };
		expect(await to(s, catalogue([]))).toBeNull();
		expect(await albumPage(s, { ...catalogue([]), search: async () => Promise.reject(new Error('offline')) })).toBeNull();
		expect(await to({ title: ' ', artist: 'Paper Moons' }, catalogue([]))).toBeNull();
		expect(await to({ title: 'Ocean Tide', artist: ' ' }, catalogue([]))).toBeNull();
		expect(albumQuery(s)).toBe('Paper Moons, Coral Choir Lilac Hours');
		expect(albumQuery({ ...s, artist: 'Paper Moons feat. Coral Choir', album: undefined })).toBe('Paper Moons Ocean Tide');
		vi.useFakeTimers();
		const slow = albumPage(s, { ...catalogue([]), search: () => new Promise(() => {}) }, 6_000);
		await vi.advanceTimersByTimeAsync(6_000);
		expect(await slow).toBeNull();
		// an album page that never answers doesn't use up the wait: the album of that name by that artist is it
		const stuck = albumPage({ ...s, artist: 'Paper Moons' }, { ...catalogue([al('A1', 'Lilac Hours', 'Paper Moons')]), songsOn: () => new Promise(() => {}) }, 6_000);
		await vi.advanceTimersByTimeAsync(3_000);
		expect((await stuck)?.id).toBe('A1');
		vi.useRealTimers();
	});
});
