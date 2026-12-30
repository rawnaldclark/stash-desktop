import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { LibraryItem } from '../api';

// The player and the library of a core that is not there: nothing plays, nothing is in it.
vi.mock('../app', async () => {
	const { readable } = await import('svelte/store');
	const none = readable([]);
	return {
		player: { state: readable({ positionMs: 0 }) },
		library: { likes: none, playlists: none, folders: none, history: none, followed: none, releases: none, counts: readable(null), loaded: readable(true), changed: readable(0) },
		sources: { status: none },
		offline: readable(false),
		mode: readable(null),
		likedKept: readable(false),
		blockedNow: none,
		blockedOf: () => null
	};
});

/** What the window keeps between starts. */
const kept = new Map<string, string>();
vi.stubGlobal('localStorage', { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v), removeItem: (k: string) => void kept.delete(k) });

/** Stash started: its core has a port and a key of its own each time. */
async function start(port: number, key: string) {
	vi.resetModules();
	vi.stubGlobal('window', { __STASH_CORE__: `http://127.0.0.1:${port}`, __STASH_KEY__: key, innerWidth: 1200, innerHeight: 800 });
	const core = await import('../core');
	const state = await import('./state.svelte');
	return { ...state, artUrl: core.artUrl };
}

const COVER = 'https://lh3.googleusercontent.com/abc=w544-h544?a=1&b=2';
const song = (key: string, art: string | undefined): LibraryItem => ({ key, title: `Song ${key}`, artist: 'Someone', refs: { youtube: 'dQw4w9WgXcQ' }, artwork: art ? [{ url: art, width: 544 }] : undefined }) as unknown as LibraryItem;
const covers = (list: { kind: string; item?: LibraryItem }[]) => list.map((e) => e.item?.artwork?.[0]?.url);

beforeEach(() => kept.clear());

describe('songs under Recent searches', () => {
	it('have their covers at the next start, which has another port and key', async () => {
		const first = await start(4001, 'one');
		first.saveRecentSong(song('none', undefined));
		first.saveRecentSong(song('file', first.artUrl('/api/art/track/12')));
		first.saveRecentSong(song('server', first.artUrl(COVER)));
		first.saveRecentSong(song('as it came', COVER)); // the core is asked for this one as well
		expect(covers(first.loadRecent())).toEqual([first.artUrl(COVER), first.artUrl(COVER), first.artUrl('/api/art/track/12'), undefined]);
		// Neither the port nor the key is kept.
		expect([...kept.values()].join()).not.toMatch(/127\.0\.0\.1|k=one/);

		const next = await start(4002, 'two');
		expect(covers(next.loadRecent())).toEqual([next.artUrl(COVER), `http://127.0.0.1:4002/api/art/remote?u=${encodeURIComponent(COVER)}&k=two`, 'http://127.0.0.1:4002/api/art/track/12?k=two', undefined]);
	});

	it('get back the covers an earlier version kept by that start’s address', async () => {
		kept.set('stash.recent2', JSON.stringify([{ kind: 'song', item: song('old', `http://127.0.0.1:3999/api/art/remote?u=${encodeURIComponent(COVER)}&k=gone`) }, { kind: 'query', q: 'toto africa' }]));
		const now = await start(4003, 'three');
		const list = now.loadRecent();
		expect(list.map((e) => e.kind)).toEqual(['song', 'query']);
		expect(covers(list)[0]).toBe(now.artUrl(COVER));
		// Another search saved writes the list anew: the song's cover stays.
		now.saveRecent('abba');
		expect(covers(now.loadRecent())).toEqual([undefined, now.artUrl(COVER), undefined]);
	});
});
