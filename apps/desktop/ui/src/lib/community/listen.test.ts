import { writable } from 'svelte/store';
import { describe, expect, it } from 'vitest';
import { INITIAL_PLAYER_STATE, type PlayerState, type QueueItem } from '../api';
import type { LibraryItem } from '../identity';
import { cleanHeard, createHeardStore, HEARD_KEEP_MS, HEARD_STORAGE_KEY, memoryKeyValue } from './heard';
import { createListenCounter, HEARD_AFTER_MS, qidName } from './listen';

const POST = 'Pl12ab34';
const entry = (key: string, qid: string): QueueItem => ({ key, title: key, artist: 'A', refs: {}, addedAt: 0, qid }) as unknown as LibraryItem as QueueItem;

/** A player whose state the test moves by hand, on a clock it moves too: `play(ms)` is that long of real playing. */
function rig() {
	let clock = 0;
	const state = writable<PlayerState>({ ...INITIAL_PLAYER_STATE });
	const heard: string[] = [];
	const counter = createListenCounter({ state, onHeard: (id) => heard.push(id), now: () => clock });
	let s: PlayerState = { ...INITIAL_PLAYER_STATE };
	const set = (patch: Partial<PlayerState>) => {
		s = { ...s, ...patch };
		state.set(s);
	};
	/** A new queue of `keys` (fresh qids, as the core makes), playing its first entry from 0. */
	const queue = (keys: string[], tag: string, playing = true) => {
		const q = keys.map((k, i) => entry(k, `${tag}${i}`));
		set({ queue: q, current: q[0]!, index: 0, positionMs: 0, playing, buffering: false });
		return q;
	};
	/** The post's Play: begin, its queue, then the core answering with the queue ids it made. */
	const playPost = (postId: string, keys: string[], tag: string, playing = true) => {
		counter.begin(postId);
		const q = queue(keys, tag, playing);
		counter.queued(postId, q.map((e) => e.qid));
		return q;
	};
	/** `ms` of real playing, the engine publishing the position every 240 ms. */
	const play = (ms: number) => {
		for (let left = ms; left > 0; ) {
			const step = Math.min(240, left);
			clock += step;
			left -= step;
			set({ positionMs: s.positionMs + step * (s.speed > 0 ? s.speed : 1) });
		}
	};
	const wait = (ms: number) => void (clock += ms);
	return { counter, heard, set, queue, playPost, play, wait, get: () => s };
}

describe('the 30 s that let this computer vote on a post', () => {
	it('30 s of the post’s songs playing from the post marks it heard, once', () => {
		const r = rig();
		r.playPost(POST, ['a', 'b'], 'q');
		r.play(HEARD_AFTER_MS - 240);
		expect(r.heard).toEqual([]);
		r.play(240);
		expect(r.heard).toEqual([POST]);
		r.play(120_000);
		expect(r.heard).toEqual([POST]);
	});

	it('a pause or buffering adds nothing, and play carries on from where it was', () => {
		const r = rig();
		r.playPost(POST, ['a'], 'q');
		r.play(20_000);
		r.set({ playing: false });
		r.wait(600_000);
		r.set({ playing: true, buffering: true });
		r.wait(10_000);
		r.set({ buffering: false });
		r.play(9_600);
		expect(r.heard).toEqual([]);
		r.play(480);
		expect(r.heard).toEqual([POST]);
	});

	it('a seek ahead adds nothing: only the time it really played', () => {
		const r = rig();
		r.playPost(POST, ['a'], 'q');
		r.play(5_000);
		r.set({ positionMs: 235_000 }); // the bar dragged to the end
		r.play(24_000);
		expect(r.heard).toEqual([]);
		r.play(1_000);
		expect(r.heard).toEqual([POST]);
	});

	it('any of its songs counts, adding up; a song queued after them doesn’t', () => {
		const r = rig();
		const q = r.playPost(POST, ['a', 'b'], 'q');
		r.play(15_000);
		r.set({ current: q[1]!, index: 1, positionMs: 0 }); // next: the post's second song
		r.play(10_000);
		r.set({ queue: [...q, entry('x', 'later')], current: entry('x', 'later'), index: 2, positionMs: 0 }); // queued after, then on to it
		r.play(60_000);
		expect(r.heard).toEqual([]);
		r.set({ current: q[0]!, index: 0, positionMs: 0 });
		r.play(5_000);
		expect(r.heard).toEqual([POST]);
	});

	it('the same song playing from anywhere else doesn’t count, before the post’s queue arrives or after', () => {
		const r = rig();
		r.queue(['a', 'z'], 'old'); // the song is already playing from a playlist
		r.counter.begin(POST);
		r.play(60_000);
		expect(r.heard).toEqual([]);
		const q = r.queue(['a'], 'q'); // the post's Play
		r.counter.queued(POST, q.map((e) => e.qid));
		r.play(10_000);
		r.queue(['a', 'z'], 'again'); // played from the playlist again
		r.play(60_000);
		expect(r.heard).toEqual([]);
	});

	it('a post longer than 100 songs: the entries the later chunks made count too, once they are named', () => {
		const r = rig();
		r.counter.begin(POST);
		const q = r.queue(['a'], 'q');
		const later = entry('b', 'later-chunk');
		r.set({ queue: [...q, later], current: later, index: 1, positionMs: 0 });
		r.play(60_000);
		expect(r.heard).toEqual([]); // not named yet
		r.counter.queued(POST, [q[0]!.qid, later.qid]); // playDescribed answers with every chunk's ids
		r.play(HEARD_AFTER_MS);
		expect(r.heard).toEqual([POST]);
	});

	it('the queue ids are the core’s numbers as the window names them', () => {
		expect(qidName(7)).toBe('q7');
		const r = rig();
		r.counter.begin(POST);
		r.queue(['a'], 'q'); // entries q0 ...
		r.set({ current: entry('a', 'q41') });
		r.counter.queued(POST, [qidName(41)]);
		r.set({ positionMs: 0 });
		r.play(HEARD_AFTER_MS);
		expect(r.heard).toEqual([POST]);
	});

	it('at 2x it still takes 30 real seconds, as the app counts', () => {
		const r = rig();
		r.playPost(POST, ['a'], 'q');
		r.set({ speed: 2 });
		r.play(15_000);
		expect(r.heard).toEqual([]);
		r.play(14_760);
		expect(r.heard).toEqual([]);
		r.play(240);
		expect(r.heard).toEqual([POST]);
	});

	it('time that passed without the song moving (a sleeping computer, a stall still shown as playing) adds nothing', () => {
		const r = rig();
		r.playPost(POST, ['a'], 'q');
		r.play(10_000);
		r.wait(3_600_000); // asleep, still "playing"
		r.set({ positionMs: r.get().positionMs + 240 });
		r.play(10_000);
		expect(r.heard).toEqual([]);
	});

	it('a Play tapped before the core answered: a queue restored meanwhile never counts, only the entries the Play made', () => {
		const r = rig();
		r.counter.begin(POST); // no queue yet
		r.queue(['a', 'z'], 'restored'); // the last session's queue, on the post's song
		r.play(60_000);
		expect(r.heard).toEqual([]);
		const q = r.queue(['a'], 'q'); // then the post's own
		r.counter.queued(POST, q.map((e) => e.qid));
		r.play(HEARD_AFTER_MS);
		expect(r.heard).toEqual([POST]);
	});

	it('played again later, the post carries on; another post’s Play counts for that one', () => {
		const r = rig();
		r.playPost(POST, ['a'], 'p');
		r.play(20_000);
		r.playPost('Other123', ['b'], 'o');
		r.play(20_000);
		r.playPost(POST, ['a'], 'p2');
		r.play(10_000);
		expect(r.heard).toEqual([POST]);
	});

	it('a song shown paused never counts, and a Play that failed counts nothing', () => {
		const r = rig();
		r.playPost(POST, ['a'], 'q', false);
		r.wait(120_000);
		r.set({ positionMs: 0 });
		expect(r.heard).toEqual([]);
		r.counter.begin('Failed123');
		r.counter.cancel('Failed123');
		r.queue(['a'], 'z');
		r.counter.queued('Failed123', ['z0']);
		r.play(60_000);
		expect(r.heard).toEqual([]);
	});
});

describe('the heard marks kept on this computer', () => {
	const DAY = 24 * 3_600_000;

	it('are kept for 91 days, then forgotten', () => {
		const kv = memoryKeyValue();
		const store = createHeardStore(kv);
		store.write({ [POST]: { at: 2 * DAY, waiting: true }, Old12345: { at: 0, waiting: false } });
		expect(HEARD_KEEP_MS).toBe(91 * DAY);
		expect(store.read(90 * DAY)).toHaveProperty('Old12345');
		expect(store.read(92 * DAY)).toEqual({ [POST]: { at: 2 * DAY, waiting: true } }); // the old one is past 91 days
		expect(store.read(94 * DAY)).toEqual({});
	});

	it('read back what was written, and clear', () => {
		const kv = memoryKeyValue();
		const store = createHeardStore(kv);
		store.write({ [POST]: { at: 5, waiting: false } });
		expect(JSON.parse(kv.get(HEARD_STORAGE_KEY)!)).toEqual({ [POST]: { at: 5, waiting: false } });
		expect(store.read(10)).toEqual({ [POST]: { at: 5, waiting: false } });
		store.clear();
		expect(store.read(10)).toEqual({});
	});

	it('a value that isn’t JSON, or isn’t marks, reads as none', () => {
		const kv = memoryKeyValue();
		kv.set(HEARD_STORAGE_KEY, '{nope');
		expect(createHeardStore(kv).read(10)).toEqual({});
		expect(cleanHeard([1, 2], 10)).toEqual({});
		expect(cleanHeard({ [POST]: { at: 'x', waiting: true }, bad: { at: 1, waiting: true }, Good1234: { at: 1, waiting: 'yes' }, Fine1234: { at: 1, waiting: false } }, 10)).toEqual({ Fine1234: { at: 1, waiting: false } });
	});
});
