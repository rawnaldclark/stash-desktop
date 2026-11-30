import { describe, expect, it } from 'vitest';
import { isMix, mixesWord, parseOpen, pileCovers, serializeOpen } from './sidebar-groups';
import type { LibraryItem } from '../api';

const song = (url?: string) => ({ key: url ?? 'x', title: 't', artwork: url ? [{ url }] : undefined }) as unknown as LibraryItem;

describe('open state', () => {
	it('starts shut: nothing stored, junk, or the wrong shape', () => {
		const shut = { playlists: false, mixes: false };
		expect(parseOpen(null)).toEqual(shut);
		expect(parseOpen('')).toEqual(shut);
		expect(parseOpen('{oops')).toEqual(shut);
		expect(parseOpen('7')).toEqual(shut);
		expect(parseOpen('{"playlists":"yes"}')).toEqual(shut);
	});
	it('remembers each group on its own', () => {
		expect(parseOpen(serializeOpen({ playlists: true, mixes: false }))).toEqual({ playlists: true, mixes: false });
		expect(parseOpen(serializeOpen({ playlists: false, mixes: true }))).toEqual({ playlists: false, mixes: true });
	});
});

describe('isMix', () => {
	it('is a followed or YouTube Music playlist, never a smart one or your own', () => {
		expect(isMix({})).toBe(false);
		expect(isMix({ followed: true })).toBe(true);
		expect(isMix({ followsTube: 'PL1' })).toBe(true);
		expect(isMix({ followed: true, rules: {} as never })).toBe(false);
	});
});

describe('pileCovers', () => {
	it('takes distinct covers across playlists, up to three, skipping songs without one', () => {
		const a = { items: [song(), song('a'), song('a'), song('b')] };
		const b = { items: [song('b'), song('c'), song('d')] };
		expect(pileCovers([a, b]).map((s) => s.artwork?.[0].url)).toEqual(['a', 'b', 'c']);
		expect(pileCovers([])).toEqual([]);
	});
});

describe('mixesWord', () => {
	it('counts', () => {
		expect(mixesWord(1)).toBe('1 mix');
		expect(mixesWord(9)).toBe('9 mixes');
	});
});
