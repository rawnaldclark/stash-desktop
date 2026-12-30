import { describe, expect, it } from 'vitest';
import type { TubeMood, TubeMoods, TubeTile } from '../core';
import { COVER_DAYS, coversOf, dayOf, MoodBook, moodHref, PAGE_MS, RETRY_MS, small, TILES_KEY, tint, type Keep } from './moods';

const DAY = 86_400_000;
const tile = (title: string, params: string): TubeTile => ({ title, params, color: '#a4c5ff' });
const art = (name: string) => `https://lh3.googleusercontent.com/${name}=w544-h544-l90-rj`;
const cover = (name: string) => `https://lh3.googleusercontent.com/${name}=w128-h128-l90-rj`;
const pageOf = (...covers: string[]): TubeMood => ({
	title: 'Chill',
	shelves: covers.length ? [{ title: 'Coffee', over: null, cards: covers.map((c, i) => ({ kind: 'playlist', playlist: { id: `VL${i}`, title: `Blend ${i}`, author: 'YouTube Music', art: art(c) } })) }] : []
});

function setup() {
	const kept = new Map<string, string>();
	const keep: Keep = { get: (k) => kept.get(k) ?? null, set: (k, v) => void kept.set(k, v) };
	const w = {
		now: new Date(2026, 10, 1, 12).getTime(),
		tiles: { moods: [tile('Chill', 'p1'), tile('Focus', 'p2')], genres: [tile('Rock', 'g1')] } as TubeMoods | null,
		page: pageOf('A', 'B') as TubeMood | null,
		tileReads: 0,
		pageReads: [] as string[],
		kept
	};
	const book = (mood?: (params: string) => Promise<TubeMood>) =>
		new MoodBook(
			keep,
			{
				moods: async () => {
					w.tileReads++;
					if (!w.tiles) throw new Error('no answer');
					return w.tiles;
				},
				mood:
					mood ??
					(async (params) => {
						w.pageReads.push(params);
						if (!w.page) throw new Error('no answer');
						return w.page;
					})
			},
			() => w.now
		);
	return { w, book };
}
const names = (t: TubeMoods) => [t.moods.map((x) => x.title), t.genres.map((x) => x.title)];
/** Lets what is ready run. */
const settle = async () => {
	for (let i = 0; i < 20; i++) await Promise.resolve();
};

describe('the tiles', () => {
	it('are read once a day, and there at once the next time', async () => {
		const { w, book } = setup();
		expect(names(book().saved())).toEqual([[], []]);
		expect(names(await book().tiles())).toEqual([['Chill', 'Focus'], ['Rock']]);
		expect(names(await book().tiles())).toEqual([['Chill', 'Focus'], ['Rock']]);
		expect(w.tileReads).toBe(1);
		w.now += DAY;
		expect(names(book().saved())).toEqual([['Chill', 'Focus'], ['Rock']]);
		await book().tiles();
		expect(w.tileReads).toBe(2);
	});
	it('are asked for once when asked for twice at the same time', async () => {
		const { w, book } = setup();
		const b = book();
		await Promise.all([b.tiles(), b.tiles()]);
		expect(w.tileReads).toBe(1);
	});
	it('stay as they were when there is no answer, and are asked for again an hour on', async () => {
		const { w, book } = setup();
		await book().tiles();
		w.now += DAY;
		w.tiles = null;
		expect(names(await book().tiles())).toEqual([['Chill', 'Focus'], ['Rock']]);
		w.now += 60_000;
		await book().tiles();
		expect(w.tileReads).toBe(2);
		w.now += RETRY_MS;
		w.tiles = { moods: [tile('Sleep', 'p3')], genres: [tile('Rock', 'g1')] };
		expect(names(await book().tiles())).toEqual([['Sleep'], ['Rock']]);
		expect(w.tileReads).toBe(3);
	});
	it('keep yesterday’s of a grid the answer came without', async () => {
		const { w, book } = setup();
		await book().tiles();
		w.now += DAY;
		w.tiles = { moods: [], genres: [tile('Pop', 'g2')] };
		expect(names(await book().tiles())).toEqual([['Chill', 'Focus'], ['Pop']]);
		await book().tiles();
		expect(w.tileReads).toBe(2);
	});
	it('are none when what was kept cannot be read', () => {
		const { w, book } = setup();
		for (const bad of ['{', 'null', '7', '{"day":1,"moods":[{"title":3}],"genres":"x"}']) {
			w.kept.set(TILES_KEY, bad);
			expect(names(book().saved())).toEqual([[], []]);
		}
	});
	it('open a page with their name in its address', () => {
		expect(moodHref(tile('Dance & electronic', 'ggMPOg1uX1JOQWZFeDByc2Jm'))).toBe('/mood/ggMPOg1uX1JOQWZFeDByc2Jm?name=Dance%20%26%20electronic');
	});
});

describe('the page a tile opens', () => {
	it('is kept half an hour', async () => {
		const { w, book } = setup();
		const b = book();
		await b.page('p1');
		await b.page('p1');
		expect(w.pageReads).toEqual(['p1']);
		w.now += PAGE_MS;
		await b.page('p1');
		expect(w.pageReads).toEqual(['p1', 'p1']);
	});
	it('is asked for again after an empty one, or none', async () => {
		const { w, book } = setup();
		const b = book();
		w.page = pageOf();
		await b.page('p1');
		w.page = null;
		await expect(b.page('p1')).rejects.toThrow('no answer');
		w.page = pageOf('A');
		expect((await b.page('p1')).shelves).toHaveLength(1);
		expect(w.pageReads).toHaveLength(3);
	});
});

describe('a tile’s covers', () => {
	it('are its page’s first two pictures, drawn small, and kept a week', async () => {
		const { w, book } = setup();
		w.page = pageOf('A', 'A', 'B', 'C');
		await book().tiles();
		expect(await book().covers('p1')).toEqual([cover('A'), cover('B')]);
		expect(book().savedCovers()).toEqual({ p1: [cover('A'), cover('B')] });
		w.now += (COVER_DAYS - 1) * DAY;
		await book().covers('p1');
		expect(w.pageReads).toHaveLength(1);
		w.now += DAY;
		w.page = pageOf('D', 'E');
		expect(await book().covers('p1')).toEqual([cover('D'), cover('E')]);
		expect(w.pageReads).toHaveLength(2);
	});
	it('are read two pages at a time, and not for a tile that left the screen while it waited', async () => {
		const { w, book } = setup();
		w.tiles = { moods: ['a', 'b', 'c', 'd'].map((p) => tile(p, p)), genres: [] };
		await book().tiles();
		const open: (() => void)[] = [];
		let most = 0;
		let now = 0;
		const b = book((params) => {
			most = Math.max(most, ++now);
			w.pageReads.push(params);
			return new Promise((done) => open.push(() => (now--, done(pageOf(params)))));
		});
		const onScreen = new Set(['a', 'b', 'c', 'd']);
		const all = Promise.all(['a', 'b', 'c', 'd'].map((p) => b.covers(p, () => onScreen.has(p))));
		await settle();
		expect(w.pageReads).toEqual(['a', 'b']);
		onScreen.delete('c');
		open.shift()!();
		await settle();
		// c gave up its turn, so d has it
		expect(w.pageReads).toEqual(['a', 'b', 'd']);
		while (open.length) open.shift()!();
		expect(await all).toEqual([[cover('a')], [cover('b')], null, [cover('d')]]);
		expect(most).toBe(2);
		// Every turn is free again.
		const again = Promise.all(['c'].map((p) => b.covers(p)));
		await settle();
		open.shift()!();
		expect(await again).toEqual([[cover('c')]]);
	});
	it('come with the page of a tile that is opened: one read, not two', async () => {
		const { w, book } = setup();
		await book().tiles();
		const b = book();
		const [covers, page] = await Promise.all([b.covers('p1'), b.page('p1')]);
		expect(covers).toEqual([cover('A'), cover('B')]);
		expect(page.title).toBe('Chill');
		expect(w.pageReads).toEqual(['p1']);
	});
	it('stay as they were when there is no answer, and go with a tile that is gone', async () => {
		const { w, book } = setup();
		await book().tiles();
		await book().covers('p1');
		await book().covers('p2');
		w.now += COVER_DAYS * DAY;
		w.page = null;
		expect(await book().covers('p1')).toBeNull();
		expect(Object.keys(book().savedCovers())).toEqual(['p1', 'p2']);
		w.tiles = { moods: [tile('Chill', 'p1')], genres: [tile('Rock', 'g1')] };
		w.page = pageOf('Z');
		await book().tiles();
		await book().covers('g1');
		expect(Object.keys(book().savedCovers()).sort()).toEqual(['g1', 'p1']);
	});
	it('are a genre’s first songs’ pictures', () => {
		const song = (a: string) => ({ kind: 'song' as const, song: { id: a, title: a, artist: 'x', album: null, duration_ms: null, art: art(a), explicit: false, artist_id: null, album_id: null } });
		expect(coversOf([{ title: 'Songs', over: null, cards: [song('s1'), song('s2'), song('s3')] }])).toEqual([cover('s1'), cover('s2')]);
		expect(coversOf([])).toEqual([]);
	});
});

describe('a tile’s looks', () => {
	it('asks YouTube’s picture hosts for the size it draws, and leaves other addresses alone', () => {
		expect(small('https://yt3.googleusercontent.com/x=w1024-h1024')).toBe('https://yt3.googleusercontent.com/x=w128-h128');
		expect(small('https://yt3.ggpht.com/x=s1080')).toBe('https://yt3.ggpht.com/x=s128');
		expect(small('https://i.ytimg.com/vi/a/maxresdefault.jpg')).toBe('https://i.ytimg.com/vi/a/maxresdefault.jpg');
	});
	it('lifts YouTube’s colour toward grey, and has one when YouTube sent none', () => {
		expect(tint('#cc0000')).toBe('rgb(189 77 77)');
		expect(tint(null)).toBe('rgb(58 58 68)');
		expect(tint('#000000')).toBe('rgb(58 58 68)');
	});
	it('counts days where the listener is', () => {
		expect(dayOf(new Date(2026, 10, 1, 23, 59).getTime()) + 1).toBe(dayOf(new Date(2026, 10, 2, 0, 1).getTime()));
	});
});
