import { describe, expect, it } from 'vitest';
import type { LibraryItem } from '../identity';
import { descriptorKey } from '../identity';
import { draftLine, frozenNote, limitsLine, listDraft, newPost, pickLists, postedAlready, postTrack, recentSongs, songDraft, type Draft, type Drafted, type PickList } from './post-draft';
import type { PostSummary } from './rules';

const item = (title: string, o: Partial<LibraryItem> = {}): LibraryItem => {
	const d = { title, artist: 'Someone', addedAt: 0, refs: {}, ...o };
	return { ...d, key: descriptorKey(d) };
};
const ART = 'https://i.scdn.co/image/';
const ready = (d: Drafted): Draft => {
	if ('problem' in d) throw new Error(d.problem);
	return d.draft;
};
const track = (t: string, art?: string) => ({ t, a: 'Someone', ...(art ? { art } : {}) });

describe('a song as a post carries it', () => {
	it('takes the library’s words for it: the cover on the web, the ISRC and the ids, not the row id or a cover of another host', () => {
		const queued = item('Alpha', { artwork: [{ url: 'http://127.0.0.1:1/api/art/track/7' }] });
		const row = { id: 7, t: 'Alpha', a: 'Someone', isrc: 'USABC1234567', yt: 'dQw4w9WgXcQ', sp: '4uLU6hMCjMI75M1A2tKUQC', art: `${ART}a` };
		const { id: _, ...carried } = row;
		expect(postTrack(queued, row)).toEqual(carried);
		expect(postTrack(queued, { ...row, art: 'https://evil.example/a.jpg' })).not.toHaveProperty('art');
	});
	it('goes as the window knows it when the library has no such song, its cover unwrapped from the core’s address', () => {
		const away = item('Beta', { refs: { youtube: 'dQw4w9WgXcQ' }, artwork: [{ url: `/api/art/remote?u=${encodeURIComponent(`${ART}b`)}` }] });
		expect(postTrack(away)).toEqual({ t: 'Beta', a: 'Someone', yt: 'dQw4w9WgXcQ', art: `${ART}b` });
	});
	it('is cut to the service’s lengths rather than refused', () => {
		expect(postTrack(item('x'), { t: 'x'.repeat(600), a: 'y' }).t).toHaveLength(1);
		expect(postTrack(item('x'.repeat(600))).t).toHaveLength(500);
	});
});

describe('a draft', () => {
	it('of a song is titled by it and has its one cover', () => {
		const d = ready(songDraft(track('A'.repeat(120), `${ART}a`)));
		expect(d).toMatchObject({ kind: 'song', covers: [`${ART}a`] });
		expect(d.title).toHaveLength(100);
		expect(newPost(d, 'Maya').body).toEqual({ track: d.tracks[0] });
	});
	it('of a list has its first four different covers and every song in order', () => {
		const tracks = ['a', 'a', 'b', 'c', 'd', 'e'].map((c, i) => track(`s${i}`, ART + c));
		const d = ready(listDraft('mix', '  Night drive ', tracks));
		expect(d).toEqual({ kind: 'mix', title: 'Night drive', covers: ['a', 'b', 'c', 'd'].map((c) => ART + c), tracks });
		expect(newPost(d, 'Maya')).toEqual({ kind: 'mix', name: 'Maya', title: 'Night drive', body: { covers: d.covers, tracks } });
	});
	it('of an empty list, or one over 500 songs, says why; 500 go', () => {
		const many = Array.from({ length: 501 }, (_, i) => track(`s${i}`));
		expect(listDraft('playlist', 'x', [])).toEqual({ problem: 'This playlist is empty.' });
		expect(listDraft('playlist', 'x', many)).toEqual({ problem: 'Too many songs to post (500 at most).' });
		expect(ready(listDraft('playlist', ' ', many.slice(1)))).toMatchObject({ title: 'Playlist' });
	});
	it('is described in the app’s words', () => {
		const song = ready(songDraft(track('A')));
		const one = ready(listDraft('playlist', 'x', [track('A')]));
		const two = ready(listDraft('mix', 'x', [track('A'), track('B')]));
		expect(draftLine(song, '')).toBe('Song · Someone');
		expect(draftLine(two, 'Maya')).toBe('Mix · 2 songs · posting as Maya');
		expect(draftLine(one, 'Maya')).toBe('Playlist · 1 song · posting as Maya');
		expect(frozenNote(song)).toBe('Everyone with Community turned on will see this song. It stays up for 90 days, and you can take it down any time.');
		expect(frozenNote(one)).toContain('this song exactly as it is now. Later changes to your playlist won’t show.');
		expect(frozenNote(two)).toContain('these 2 songs exactly as they are now. Later changes to your mix won’t show.');
		expect(limitsLine({ postsLeftToday: 2, spotsFree: 19, blocked: false })).toBe('2 of 3 posts left today · 19 of 20 spots free');
	});
});

it('a post that went up without an answer is found among your own', () => {
	const d = ready(songDraft(track('Alpha')));
	const sentAt = 1_790_000_000_000;
	const mine: PostSummary = { id: 'AAAAAAAA', kind: 'song', title: 'Alpha', artist: 'Someone', name: 'Maya', count: 1, covers: [], createdAt: sentAt + 2000, up: 0, down: 0, myVote: 0, mine: true, heard: true, hidden: false };
	expect(postedAlready(d, [mine], sentAt)?.id).toBe('AAAAAAAA');
	for (const other of [{ title: 'Beta' }, { artist: 'Else' }, { kind: 'mix' as const }, { count: 2 }, { createdAt: sentAt - 3_600_000 }]) expect(postedAlready(d, [{ ...mine, ...other }], sentAt)).toBeUndefined();
});

describe('the picker', () => {
	const list = (name: string, n = 1): PickList => ({ kind: 'playlist', id: name, name, items: Array.from({ length: n }, (_, i) => item(`s${i}`)) });
	it('lists the playlists by name without the empty ones, narrowed by the words typed', () => {
		const all = [list('Zebra'), list('sad boy hours'), list('Café nights'), list('Empty', 0)];
		expect(pickLists(all, '').map((l) => l.name)).toEqual(['Café nights', 'sad boy hours', 'Zebra']);
		expect(pickLists(all, 'cafe NI').map((l) => l.name)).toEqual(['Café nights']);
		expect(pickLists(all, 'nothing')).toEqual([]);
	});
	it('lists what was played here lately, each song once, at most 20', () => {
		const plays = ['a', 'b', 'a', 'c'].map((t) => ({ item: item(t) }));
		expect(recentSongs([{ item: item('phone'), origin: 'Pixel' }, ...plays]).map((i) => i.title)).toEqual(['a', 'b', 'c']);
		expect(recentSongs(Array.from({ length: 50 }, (_, i) => ({ item: item(`n${i}`) })))).toHaveLength(20);
	});
});
