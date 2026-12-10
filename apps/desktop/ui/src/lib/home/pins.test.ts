import { describe, expect, it } from 'vitest';
import type { HistoryEntry, LibraryItem } from '../api';
import { GRID_SLOTS, MAX_PINS, addPin, fillSlots, isPinned, movePin, parsePins, pinKey, recentAlbums, removePin, resolvePins, serializePins, type PinRef } from './pins';

const pl = (id: string): PinRef => ({ kind: 'playlist', id });
const al = (id: string, source = 'lib'): PinRef => ({ kind: 'album', source, id });
const LIKED: PinRef = { kind: 'liked' };
const keys = (l: readonly PinRef[]) => l.map(pinKey);

describe('pinKey', () => {
	it('tells kinds, ids and sources apart', () => {
		expect(new Set([pinKey(LIKED), pinKey(pl('1')), pinKey({ kind: 'mix', id: '1' }), pinKey(al('1')), pinKey(al('1', 'youtube'))]).size).toBe(5);
	});
});

describe('parsePins', () => {
	it('reads back what was stored', () => {
		const list = [LIKED, pl('7'), { kind: 'mix', id: 'daily' } as PinRef, al('9')];
		expect(parsePins(serializePins(list))).toEqual(list);
	});

	it('is empty for nothing, damage or the wrong shape', () => {
		expect(parsePins(null)).toEqual([]);
		expect(parsePins('')).toEqual([]);
		expect(parsePins('{oops')).toEqual([]);
		expect(parsePins('{"kind":"liked"}')).toEqual([]);
	});

	it('skips entries that are not pins and keeps the rest in order', () => {
		const raw = JSON.stringify([null, 3, 'x', { kind: 'playlist' }, { kind: 'playlist', id: '' }, { kind: 'album', id: '1' }, { kind: 'song', id: '1' }, pl('2'), LIKED]);
		expect(parsePins(raw)).toEqual([pl('2'), LIKED]);
	});

	it('keeps a repeated pin once and cuts a long list', () => {
		expect(parsePins(JSON.stringify([pl('1'), pl('2'), pl('1')]))).toEqual([pl('1'), pl('2')]);
		const many = Array.from({ length: MAX_PINS + 5 }, (_, i) => pl(String(i)));
		expect(parsePins(JSON.stringify(many))).toHaveLength(MAX_PINS);
	});

	it('does not let stored extras through', () => {
		expect(parsePins(JSON.stringify([{ kind: 'playlist', id: '1', name: 'Old name', art: 'x' }]))).toEqual([pl('1')]);
	});
});

describe('addPin / removePin / movePin', () => {
	it('adds last, once', () => {
		const a = addPin([pl('1')], pl('2'));
		expect(keys(a)).toEqual(['playlist:1', 'playlist:2']);
		expect(addPin(a, pl('1'))).toEqual(a);
	});

	it('does not grow past the cap, and does not change the list it was given', () => {
		const full = Array.from({ length: MAX_PINS }, (_, i) => pl(String(i)));
		expect(addPin(full, pl('x'))).toHaveLength(MAX_PINS);
		const before = [pl('1')];
		addPin(before, pl('2'));
		expect(before).toEqual([pl('1')]);
	});

	it('removes by identity', () => {
		expect(removePin([pl('1'), LIKED, pl('2')], LIKED)).toEqual([pl('1'), pl('2')]);
		expect(removePin([pl('1')], pl('9'))).toEqual([pl('1')]);
		expect(isPinned([pl('1')], pl('1'))).toBe(true);
		expect(isPinned([pl('1')], al('1'))).toBe(false);
	});

	it('moves one pin and keeps the others in order', () => {
		const l = [pl('a'), pl('b'), pl('c'), pl('d')];
		expect(keys(movePin(l, 0, 2))).toEqual(['playlist:b', 'playlist:c', 'playlist:a', 'playlist:d']);
		expect(keys(movePin(l, 3, 0))).toEqual(['playlist:d', 'playlist:a', 'playlist:b', 'playlist:c']);
		expect(keys(movePin(l, 1, 99))).toEqual(['playlist:a', 'playlist:c', 'playlist:d', 'playlist:b']);
		expect(movePin(l, 9, 0)).toEqual(l);
	});
});

describe('resolvePins', () => {
	it('drops, silently, the pins whose target is gone, keeping the order', () => {
		const names: Record<string, string> = { 'playlist:1': 'One', 'playlist:3': 'Three' };
		const got = resolvePins([pl('1'), pl('2'), pl('3')], (r) => names[pinKey(r)]);
		expect(got.map((g) => g.found)).toEqual(['One', 'Three']);
	});
});

describe('fillSlots', () => {
	const f = (...refs: PinRef[]) => refs.map((ref) => ({ ref, found: pinKey(ref) }));

	it('puts pins first, then recents that are not pinned, up to eight', () => {
		const recent = f(al('1'), al('2'), al('3'), al('4'), al('5'), al('6'), al('7'), al('8'));
		const out = fillSlots(f(LIKED, pl('1')), recent.filter((r) => pinKey(r.ref) !== 'album:lib/2').concat(f(pl('1'))));
		expect(out).toHaveLength(GRID_SLOTS);
		expect(out.slice(0, 2).map((s) => [s.key, s.pinned])).toEqual([['liked', true], ['playlist:1', true]]);
		expect(out.slice(2).every((s) => !s.pinned)).toBe(true);
		expect(out.map((s) => s.key)).not.toContain('album:lib/2');
		expect(new Set(out.map((s) => s.key)).size).toBe(out.length);
	});

	it('skips a recent that is already pinned', () => {
		const out = fillSlots(f(al('1')), f(al('1'), al('2')));
		expect(out.map((s) => [s.key, s.pinned])).toEqual([['album:lib/1', true], ['album:lib/2', false]]);
	});

	it('shows only recents when nothing is pinned, and nothing at all when there are none', () => {
		expect(fillSlots([], f(al('1'), al('2'))).every((s) => !s.pinned)).toBe(true);
		expect(fillSlots([], [])).toEqual([]);
	});

	it('never cuts pins to fit, and then adds no recents', () => {
		const pins = f(...Array.from({ length: 10 }, (_, i) => pl(String(i))));
		const out = fillSlots(pins, f(al('1')));
		expect(out).toHaveLength(10);
		expect(out.every((s) => s.pinned)).toBe(true);
	});

	it('counts a repeat among the recents once', () => {
		expect(fillSlots([], f(al('1'), al('1'))).map((s) => s.key)).toEqual(['album:lib/1']);
	});
});

describe('recentAlbums', () => {
	const song = (key: string, album: string | undefined, albumRefs?: Record<string, string>, artwork?: { url: string }[]): LibraryItem => ({ key, title: key, artist: 'Ann', ...(album ? { album } : {}), ...(albumRefs ? { albumRefs } : {}), ...(artwork ? { artwork } : {}), refs: {}, addedAt: 0 }) as LibraryItem;
	const h = (item: LibraryItem, origin?: string): HistoryEntry => ({ item, playedAt: 0, ...(origin ? { origin } : {}) });
	const mine = (e: HistoryEntry) => !e.origin;

	it('lists each album once, newest first, with the name and cover to draw', () => {
		const out = recentAlbums([h(song('a', 'One', { lib: '5' }, [{ url: 'u' }])), h(song('b', 'Two', { lib: '6' })), h(song('c', 'One', { lib: '5' }))], mine);
		expect(out.map((o) => pinKey(o.ref))).toEqual(['album:lib/5', 'album:lib/6']);
		expect(out[0]!.found).toEqual({ title: 'One', artist: 'Ann', artwork: [{ url: 'u' }] });
		expect(out[1]!.found.artwork).toBeUndefined();
	});

	it('skips songs with no album page, other devices’ plays, and stops at the limit', () => {
		const out = recentAlbums([h(song('a', 'One')), h(song('b', undefined, { lib: '1' })), h(song('c', 'Far', { lib: '9' }), 'phone'), h(song('d', 'X', { lib: '2' })), h(song('e', 'Y', { lib: '3' }))], mine, 2);
		expect(out.map((o) => pinKey(o.ref))).toEqual(['album:lib/2', 'album:lib/3']);
	});
});
