import { describe, expect, it, vi } from 'vitest';
import { artistPage, primaryArtist } from './artist-jump';

const yt = (id: string, name: string) => ({ sourceId: 'youtube', id, name });

describe("go to artist, for a song that came as its words only (a session's song)", () => {
	it("finds the artist whose name is the credit's, whatever its case or accents", async () => {
		const search = vi.fn(async () => ({ artists: [yt('UC1', 'The Cranberries Tribute'), yt('UC2', 'The Cranberries')] }));
		expect(await artistPage('the cranberries', search)).toEqual({ sourceId: 'youtube', id: 'UC2' });
		expect(await artistPage('Beyonce', async () => ({ artists: [yt('UC3', 'Beyoncé')] }))).toEqual({ sourceId: 'youtube', id: 'UC3' });
	});

	it("finds the artist the search puts in its top card, where the artists row leaves them out", async () => {
		const search = vi.fn(async () => ({ artists: [yt('UCt', 'Thom Yorke')], topPick: { kind: 'artist', artist: yt('UCr', 'Radiohead') } }));
		expect(await artistPage('Radiohead', search)).toEqual({ sourceId: 'youtube', id: 'UCr' });
		expect(await artistPage('Radiohead', async () => ({ artists: [], topPick: { kind: 'track' } }))).toBeNull();
	});

	it('a credit of several goes to the first of them; a name with a comma in it is asked whole first', async () => {
		const asked: string[] = [];
		const search = async (q: string) => (asked.push(q), { artists: q === 'Besomorph' ? [yt('UCb', 'Besomorph')] : [] });
		expect(await artistPage('Besomorph, N3wport, Nito-Onna', search)).toEqual({ sourceId: 'youtube', id: 'UCb' });
		expect(asked).toEqual(['Besomorph, N3wport, Nito-Onna', 'Besomorph']);
		expect(await artistPage('Tyler, The Creator', async () => ({ artists: [yt('UCt', 'Tyler, The Creator')] }))).toEqual({ sourceId: 'youtube', id: 'UCt' });
		expect(primaryArtist('Drake & Future')).toBe('Drake');
		expect(primaryArtist('Calvin Harris feat. Rihanna')).toBe('Calvin Harris');
		expect(primaryArtist('Radiohead')).toBe('Radiohead');
	});

	it('nobody of that name, a search that fails, or no answer in time: null (the caller searches for the name)', async () => {
		expect(await artistPage('Nobody Known', async () => ({ artists: [yt('UC9', 'Somebody Else')] }))).toBeNull();
		expect(await artistPage('Radiohead', async () => Promise.reject(new Error('offline')))).toBeNull();
		expect(await artistPage('  ', async () => ({ artists: [] }))).toBeNull();
		vi.useFakeTimers();
		const slow = artistPage('Radiohead', () => new Promise(() => {}), 4_000);
		await vi.advanceTimersByTimeAsync(4_000);
		expect(await slow).toBeNull();
		vi.useRealTimers();
	});
});
