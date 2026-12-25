import { describe, expect, it, vi } from 'vitest';
import { albumPage, albumQuery, type AlbumsFound } from './album-jump';

const al = (id: string, title: string, artist: string) => ({ sourceId: 'youtube', id, title, artist });
const song = (title: string, artist: string, album?: string, id?: string) => ({ title, artist, album, page: id ? { sourceId: 'youtube', id } : null });
const none: AlbumsFound = { albums: [], songs: [] };

describe('go to album, for a song that doesn’t know its album’s page', () => {
	it('finds the album of that name by that artist, whatever its case or accents, with one search', async () => {
		const search = vi.fn(async () => ({ albums: [al('A1', 'Lilac Hours', 'Somebody Else'), al('A2', 'Lílac HOURS', 'Paper Moons')], songs: [] }));
		expect(await albumPage({ title: 'Ocean Tide', artist: 'Paper Moons, Coral Choir', album: 'Lilac Hours' }, search)).toEqual({ sourceId: 'youtube', id: 'A2' });
		expect(search.mock.calls).toEqual([['Paper Moons Lilac Hours']]);
	});

	it('takes the edition asked for by name before another, and another edition when that is all there is', async () => {
		const both = async () => ({ albums: [al('A1', 'Lilac Hours', 'Paper Moons'), al('A2', 'Lilac Hours (Deluxe Edition)', 'Paper Moons')], songs: [] });
		const s = { title: 'x', artist: 'Paper Moons' };
		expect((await albumPage({ ...s, album: 'Lilac Hours (Deluxe Edition)' }, both))!.id).toBe('A2');
		expect((await albumPage({ ...s, album: 'Lilac Hours' }, both))!.id).toBe('A1');
		expect((await albumPage({ ...s, album: 'Lilac Hours - Single' }, both))!.id).toBe('A1');
		expect((await albumPage({ ...s, album: 'Lilac Hours [Remastered] (Live)' }, both))!.id).toBe('A1');
	});

	it('takes a compilation only under its own name', async () => {
		const search = async () => ({ albums: [al('A1', 'Summer Nights', 'Various Artists'), al('A2', 'Summer Nights 2', 'Various Artists')], songs: [] });
		expect((await albumPage({ title: 'x', artist: 'Paper Moons', album: 'Summer Nights' }, search))!.id).toBe('A1');
		expect(await albumPage({ title: 'x', artist: 'Paper Moons', album: 'Summer Nights (Deluxe)' }, search)).toBeNull();
	});

	it('a song on the album says where the album is when the albums don’t', async () => {
		const search = async () => ({ albums: [], songs: [song('Other', 'Somebody Else', 'Lilac Hours', 'A9'), song('Other', 'Paper Moons', 'Lilac Hours', 'A3')] });
		expect((await albumPage({ title: 'x', artist: 'Paper Moons', album: 'Lilac Hours' }, search))!.id).toBe('A3');
	});

	it('a song that names no album goes to the album that very song is on', async () => {
		const search = vi.fn(async () => ({ albums: [al('A1', 'Ocean Tide', 'Tribute Band')], songs: [song('Ocean Tide (Live)', 'Paper Moons', 'Live', 'A4'), song('Ocean Tide', 'Paper Moons', 'Lilac Hours'), song('Ocean Tide', 'Paper Moons & Coral Choir', 'Lilac Hours', 'A5')] }));
		expect((await albumPage({ title: 'Ocean Tide', artist: 'Paper Moons' }, search))!.id).toBe('A5');
		expect(search.mock.calls).toEqual([['Paper Moons Ocean Tide']]);
	});

	it('a song that names no album, found with its album’s name but no page: the album of that name', async () => {
		const found = [song('Ocean Tide', 'Paper Moons'), song('Ocean Tide', 'Tribute Band', 'Karaoke'), song('Ocean Tide', 'Paper Moons', 'Lilac Hours')];
		const search = vi.fn(async (q: string) => (q.endsWith('Lilac Hours') ? { albums: [al('A1', 'Lilac Hours', 'Tribute Band'), al('A2', 'Lilac Hours', 'Paper Moons')], songs: [] } : { albums: [], songs: found }));
		const s = { title: 'Ocean Tide', artist: 'Paper Moons' };
		expect((await albumPage(s, search))!.id).toBe('A2');
		expect(search.mock.calls).toEqual([['Paper Moons Ocean Tide'], ['Paper Moons Lilac Hours']]);
		// the first answer has the album already: one search
		const once = vi.fn(async () => ({ albums: [al('A3', 'Lilac Hours', 'Paper Moons')], songs: found }));
		expect((await albumPage(s, once))!.id).toBe('A3');
		expect(once).toHaveBeenCalledTimes(1);
		// no page of that album anywhere, or only another song of the artist's was found: the words are searched for
		expect(await albumPage(s, async () => ({ albums: [al('A4', 'Other Hours', 'Paper Moons')], songs: found }))).toBeNull();
		expect(await albumPage(s, async () => ({ albums: [al('A5', 'Lilac Hours', 'Paper Moons')], songs: [song('River Tide', 'Paper Moons', 'Lilac Hours')] }))).toBeNull();
	});

	it('never goes to another album than the one the song names', async () => {
		const search = async () => ({ albums: [al('A1', 'Greatest Hits', 'Paper Moons')], songs: [song('Ocean Tide', 'Paper Moons', 'Greatest Hits', 'A1')] });
		expect(await albumPage({ title: 'Ocean Tide', artist: 'Paper Moons', album: 'Lilac Hours' }, search)).toBeNull();
	});

	it('nothing found, a search that fails, no words, or no answer in time: null (the caller searches for the words)', async () => {
		const s = { title: 'Ocean Tide', artist: 'Paper Moons, Coral Choir', album: 'Lilac Hours' };
		expect(await albumPage(s, async () => none)).toBeNull();
		expect(await albumPage(s, async () => Promise.reject(new Error('offline')))).toBeNull();
		expect(await albumPage({ title: ' ', artist: 'Paper Moons' }, async () => none)).toBeNull();
		expect(await albumPage({ title: 'Ocean Tide', artist: ' ' }, async () => none)).toBeNull();
		expect(albumQuery(s)).toBe('Paper Moons Lilac Hours');
		expect(albumQuery({ ...s, album: undefined })).toBe('Paper Moons Ocean Tide');
		vi.useFakeTimers();
		const slow = albumPage(s, () => new Promise(() => {}), 6_000);
		await vi.advanceTimersByTimeAsync(6_000);
		expect(await slow).toBeNull();
		vi.useRealTimers();
	});
});
