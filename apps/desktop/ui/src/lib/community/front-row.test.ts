import { describe, expect, it } from 'vitest';
import type { Live, StationSummary } from '../sessions/rules';
import type { StripCard } from '../sessions/strip';
import { factsOf, FRONT_NEXT, frontIndex, type FrontLayer, frontLayers, frontRow, kickerOf, litWords, nextAfter, plain, postSentence, sentenceOf, WORD_EVERY_MS, WORD_FIRST_MS } from './front-row';
import type { PostSummary } from './rules';

const post = (n: number, more: Partial<PostSummary> = {}): PostSummary => ({ id: `POST000${n}`, kind: 'playlist', title: `t${n}`, name: 'Maya', count: 4, covers: [], createdAt: 0, up: 9 - n, down: 0, myVote: 0, heard: false, mine: false, ...more }) as PostSummary;
const posts = (n: number) => Array.from({ length: n }, (_, i) => post(i));
const live = (id: string, more: Partial<Live> = {}, station: Partial<StationSummary> = {}): StripCard => ({
	station: { id, name: id, hostName: null, vibe: null, up: 0, down: 0, followers: 0, ...station },
	live: { room: `ROOM${id}`, track: null, listeners: 0, paused: false, full: false, ...more }
});
const ids = (row: { id: string }[]) => row.map((f) => f.id);

describe('who stands in Front row', () => {
	it('is a station, three posts, the second station, then the rest', () => {
		expect(ids(frontRow(posts(8), [live('A'), live('B'), live('C')]))).toEqual(['lA', 'pPOST0000', 'pPOST0001', 'pPOST0002', 'lB', 'pPOST0003', 'pPOST0004']);
	});
	it('leaves out a full session and your own', () => {
		expect(ids(frontRow(posts(1), [live('A', { full: true }), live('ME'), live('C')], 'ME'))).toEqual(['lC', 'pPOST0000']);
	});
	it('is what there is in a quiet week', () => {
		expect(ids(frontRow(posts(1), []))).toEqual(['pPOST0000']);
		expect(ids(frontRow([], [live('A')]))).toEqual(['lA']);
		expect(frontRow([], [])).toEqual([]);
	});
	it('goes round for the next ones, never twice and never the one in front', () => {
		const row = frontRow(posts(5), []);
		expect(ids(nextAfter(row, 4))).toEqual(['pPOST0000', 'pPOST0001', 'pPOST0002']);
		expect(nextAfter(row, 0)).toHaveLength(FRONT_NEXT);
		expect(ids(nextAfter(row.slice(0, 2), 1))).toEqual(['pPOST0000']);
		expect(nextAfter(row.slice(0, 1), 0)).toEqual([]);
	});
	it('goes back to the first when the one in front has left', () => {
		const row = frontRow(posts(3), []);
		expect(frontIndex(row, 'pPOST0002')).toBe(2);
		expect(frontIndex(row, 'gone')).toBe(0);
		expect(frontIndex(row, null)).toBe(0);
	});
});

describe('what stands at the front', () => {
	const row = (n: number, ...l: StripCard[]) => frontRow(posts(n), l);
	const said = (layers: FrontLayer[]) => layers.map((l) => `${l.item.id}${l.over ? ' over' : ''}`);
	it('dissolves in over the last one, which stays whole under it', () => {
		const [a, b] = row(2);
		const first = frontLayers([], a, 0);
		expect(said(first)).toEqual(['pPOST0000']);
		expect(said(frontLayers(first, b, 1))).toEqual(['pPOST0000', 'pPOST0001 over']);
	});
	it('is a station that answered late the same way, and what stands never fades in again at the next change', () => {
		const [post0] = row(2);
		const [jo] = row(2, live('A'));
		const late = frontLayers(frontLayers([], post0, 0), jo, 1);
		expect(said(late)).toEqual(['pPOST0000', 'lA over']);
		// The station's cover is whole: it alone is left. Then the first turn.
		const alone = late.slice(-1);
		const turned = frontLayers(alone, post0, 2);
		expect(said(turned)).toEqual(['lA over', 'pPOST0000 over']);
		expect(turned[0]).toBe(alone[0]);
		// With nothing before it a station is simply there, and stays so.
		expect(said(frontLayers(frontLayers([], jo, 0), post0, 1))).toEqual(['lA', 'pPOST0000 over']);
	});
	it('keeps its place when only its votes or its song changed', () => {
		const [jo] = row(0, live('A'));
		const [next] = row(0, live('A', { listeners: 3 }));
		const same = frontLayers(frontLayers([], jo, 0), next, 1);
		expect(same).toEqual([{ n: 0, item: next, over: false }]);
	});
	it('changes at once with motion off, and is empty with nothing to show', () => {
		const [a, b] = row(2);
		expect(frontLayers(frontLayers([], a, 0, true), b, 1, true)).toEqual([{ n: 1, item: b, over: false }]);
		expect(frontLayers(frontLayers([], a, 0), undefined, 1)).toEqual([]);
	});
});

describe('its sentences', () => {
	it('say who did what, the names bright', () => {
		expect(postSentence(post(1, { title: 'Late night drive' }))).toEqual([
			{ text: 'Maya', strong: true },
			{ text: ' made ', strong: false },
			{ text: 'Late night drive', strong: true }
		]);
		expect(plain(postSentence(post(1, { kind: 'song', name: 'Sam', title: 'Climb' })))).toBe('Sam posted Climb');
		expect(plain(postSentence(post(1, { mine: true, title: 'Climb' })))).toBe('You made Climb');
		expect(plain(postSentence(post(1, { name: '', title: 'Climb' })))).toBe('Someone made Climb');
	});
	it("say who's live and what's on, or only who", () => {
		const [jo] = frontRow([], [live('A', { track: { t: 'Let It Happen', a: 'Tame Impala' }, listeners: 14 }, { hostName: 'Jo' })]);
		expect(plain(sentenceOf(jo!))).toBe('Jo is live, playing Let It Happen');
		expect(factsOf(jo!)).toBe('Tame Impala · 14 here');
		expect(kickerOf(jo!, 0)).toBe('Live now');
		const [quiet] = frontRow([], [live('Night shift')]);
		expect(plain(sentenceOf(quiet!))).toBe('Night shift is live');
		expect(factsOf(quiet!)).toBe('Just the host');
	});
	it('have what it is under them', () => {
		const [list, song] = frontRow([post(1, { count: 42 }), post(2, { kind: 'song', artist: 'Laura Misch' })], []);
		expect(factsOf(list!)).toBe('Playlist · 42 songs');
		expect(factsOf(song!)).toBe('Laura Misch');
		expect(kickerOf(list!, 3 * 86_400_000)).toBe('3 days ago');
	});
	it('light up word by word, and hold every character', () => {
		const pieces = postSentence(post(1, { title: 'Late  night drive' }));
		const words = litWords(pieces);
		expect(words.map((w) => w.text).join('')).toBe(plain(pieces));
		expect(words.filter((w) => w.strong).map((w) => w.text.trim())).toEqual(['Maya', 'Late', 'night', 'drive']);
		expect(words.map((w) => w.at)).toEqual([0, 1, 2, 3, 4].map((i) => WORD_FIRST_MS + i * WORD_EVERY_MS));
	});
});
