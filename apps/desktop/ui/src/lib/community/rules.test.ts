import { describe, expect, it } from 'vitest';
import { cleanMe, cleanPost, cleanSummary, cleanVoteResult, isPostId, MAX_NAME, MAX_TITLE } from './rules';

const base = (o: Record<string, unknown> = {}) => ({ id: 'AAAAAAAA', kind: 'playlist', title: 'Late night', name: 'Maya', count: 12, createdAt: 1_790_000_000_000, up: 3, down: 1, ...o });
const COVER = 'https://i.scdn.co/image/ab67616d';

describe('post ids', () => {
	it('are 8 letters or digits', () => {
		expect(isPostId('AbC12345')).toBe(true);
		for (const bad of ['', 'short', 'toolong123', 'has space', '../../x1', 'ünïcode1', 12345678, null, undefined]) expect(isPostId(bad)).toBe(false);
	});
});

describe('a post in a list', () => {
	it('keeps the known fields and defaults what the service didn’t say', () => {
		const p = cleanSummary(base({ covers: [COVER], extra: 'ignored', myVote: -1, mine: true, heard: true }))!;
		expect(p).toEqual({ id: 'AAAAAAAA', kind: 'playlist', title: 'Late night', name: 'Maya', count: 12, covers: [COVER], createdAt: 1_790_000_000_000, up: 3, down: 1, myVote: -1, mine: true, heard: true, hidden: false });
		expect(cleanSummary(base())).toMatchObject({ myVote: 0, mine: false, heard: false, hidden: false, covers: [] });
	});

	it('Your posts carry hidden and when the post leaves', () => {
		expect(cleanSummary(base({ hidden: true, expiresAt: 1_797_000_000_000 }))).toMatchObject({ hidden: true, expiresAt: 1_797_000_000_000 });
		expect(cleanSummary(base({ expiresAt: -5 }))!.expiresAt).toBeUndefined();
		expect(cleanSummary(base({ expiresAt: '1797000000000' }))!.expiresAt).toBeUndefined();
	});

	it('a song post keeps its cover and artist', () => {
		expect(cleanSummary(base({ kind: 'song', count: 1, art: COVER, artist: 'Death Plus' }))).toMatchObject({ art: COVER, artist: 'Death Plus' });
	});

	it('is left out when it is not a post: wrong shape, id, kind, count or numbers', () => {
		for (const bad of [null, 'x', [], 7, {}, base({ id: 'nope' }), base({ kind: 'album' }), base({ title: '' }), base({ title: '   ' }), base({ title: 5 }), base({ count: 0 }), base({ count: 501 }), base({ count: 1.5 }), base({ count: '12' }), base({ createdAt: 0 }), base({ createdAt: '1' }), base({ up: -1 }), base({ down: 1e12 }), base({ up: NaN })]) {
			expect(cleanSummary(bad)).toBeNull();
		}
	});

	it('cuts texts to the service’s lengths, and drops control and bidi characters', () => {
		const p = cleanSummary(base({ title: `${'x'.repeat(150)}`, name: 'N'.repeat(60) }))!;
		expect(p.title.length).toBe(MAX_TITLE);
		expect(p.name.length).toBe(MAX_NAME);
		expect(cleanSummary(base({ title: 'Hel\u202Elo\u0000 you' }))!.title).toBe('Hello you');
		expect(cleanSummary(base({ title: `${'a'.repeat(99)}😀` }))!.title).toBe('a'.repeat(99)); // never half an emoji
	});

	it('a name that is missing or not text reads as empty, not as a lost post', () => {
		expect(cleanSummary(base({ name: undefined }))!.name).toBe('');
		expect(cleanSummary(base({ name: 4 }))!.name).toBe('');
	});

	it('keeps only cover-host https covers, at most four', () => {
		const p = cleanSummary(base({ covers: [COVER, 'http://i.scdn.co/x', 'https://evil.example/x', `${COVER}2`, `${COVER}3`] }))!;
		expect(p.covers).toEqual([COVER, `${COVER}2`]); // the first four are read; the fifth is past the service's own limit
		expect(cleanSummary(base({ covers: [5, null, 'javascript:alert(1)', COVER] }))!.covers).toEqual([COVER]);
		expect(cleanSummary(base({ covers: 'https://i.scdn.co/x' }))!.covers).toEqual([]);
		expect(cleanSummary(base({ kind: 'song', art: 'https://evil.example/a.jpg' }))!.art).toBeUndefined();
	});

	it('a vote that is not -1, 0 or 1 reads as none', () => {
		expect(cleanSummary(base({ myVote: 2 }))!.myVote).toBe(0);
		expect(cleanSummary(base({ myVote: '1' }))!.myVote).toBe(0);
		expect(cleanSummary(base({ mine: 'yes', heard: 1 }))).toMatchObject({ mine: false, heard: false });
	});
});

describe('an opened post', () => {
	it('a playlist or mix carries its cleaned songs; a song that is not one is left out', () => {
		const p = cleanPost(base({ tracks: [{ t: 'One', a: 'A', art: COVER, yt: 'dQw4w9WgXcQ', junk: 1 }, { t: '', a: 'A' }, 'x', { t: 'Two', a: 'B', art: 'https://evil.example/x' }] }))!;
		expect(p.tracks).toEqual([{ t: 'One', a: 'A', yt: 'dQw4w9WgXcQ', art: COVER }, { t: 'Two', a: 'B' }]);
	});

	it('holds at most 500 songs', () => {
		const tracks = Array.from({ length: 600 }, (_, i) => ({ t: `s${i}`, a: 'A' }));
		expect(cleanPost(base({ tracks }))!.tracks!.length).toBe(500);
	});

	it('a song post carries its one song', () => {
		expect(cleanPost(base({ kind: 'song', count: 1, track: { t: 'S', a: 'A' } }))!.track).toEqual({ t: 'S', a: 'A' });
		expect(cleanPost(base({ kind: 'song', count: 1, track: { t: 'S' } }))).toBeNull();
		expect(cleanPost(base({ kind: 'song', count: 1 }))).toBeNull();
	});

	it('with no playable song, or a summary that is not one, is not a post', () => {
		expect(cleanPost(base({ tracks: [] }))).toBeNull();
		expect(cleanPost(base({ tracks: [{ t: 1 }] }))).toBeNull();
		expect(cleanPost(base({}))).toBeNull();
		expect(cleanPost(base({ tracks: 'x' }))).toBeNull();
		expect(cleanPost(base({ id: 'x', tracks: [{ t: 'a', a: 'b' }] }))).toBeNull();
		expect(cleanPost(null)).toBeNull();
	});
});

describe('the other answers', () => {
	it('a vote’s answer is its counts and the vote as stored', () => {
		expect(cleanVoteResult({ up: 4, down: 0, myVote: 1, extra: true })).toEqual({ up: 4, down: 0, myVote: 1 });
		for (const bad of [null, [], { up: 1, down: 0 }, { up: -1, down: 0, myVote: 0 }, { up: 1, down: 0, myVote: 2 }, { up: '1', down: 0, myVote: 0 }]) expect(cleanVoteResult(bad)).toBeNull();
	});

	it('Me is the posting limits left', () => {
		expect(cleanMe({ postsLeftToday: 2, spotsFree: 17, blocked: false })).toEqual({ postsLeftToday: 2, spotsFree: 17, blocked: false });
		for (const bad of [null, {}, { postsLeftToday: 2, spotsFree: 17 }, { postsLeftToday: -1, spotsFree: 1, blocked: false }, { postsLeftToday: 1, spotsFree: 1, blocked: 'no' }]) expect(cleanMe(bad)).toBeNull();
	});
});
