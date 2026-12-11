import { describe, expect, it } from 'vitest';
import { arrivedWhole, markedId, mayOpen, openedHref, searchUrl, tidalLinkKind } from './link-open';

describe('searchUrl', () => {
	it('adds open only when asked, and never to an empty box', () => {
		expect(searchUrl(' abc ')).toBe('/search?q=abc');
		expect(searchUrl('https://tidal.com/album/1', true)).toBe('/search?q=https%3A%2F%2Ftidal.com%2Falbum%2F1&open=1');
		expect(searchUrl('  ', true)).toBe('/search');
	});
});

describe('arrivedWhole', () => {
	it('is paste and drop, not typing', () => {
		expect(arrivedWhole('insertFromPaste')).toBe(true);
		expect(arrivedWhole('insertFromDrop')).toBe(true);
		expect(arrivedWhole('insertText')).toBe(false);
		expect(arrivedWhole('deleteContentBackward')).toBe(false);
		expect(arrivedWhole(undefined)).toBe(false);
	});
});

describe('mayOpen', () => {
	it('reads open=1 only', () => {
		expect(mayOpen(new URLSearchParams('q=x&open=1'))).toBe(true);
		expect(mayOpen(new URLSearchParams('q=x'))).toBe(false);
		expect(mayOpen(new URLSearchParams('q=x&open=0'))).toBe(false);
	});
});

describe('tidalLinkKind', () => {
	it('tells albums and songs by their address, and nothing else', () => {
		expect(tidalLinkKind('https://tidal.com/album/5899')).toBe('album');
		expect(tidalLinkKind('https://listen.tidal.com/browse/album/58990523/track/5')).toBe('album');
		expect(tidalLinkKind('https://tidal.com/us/browse/track/5')).toBe('song');
		expect(tidalLinkKind('https://tidal.com/playlist/abc')).toBe(null);
		expect(tidalLinkKind('https://open.spotify.com/album/abc')).toBe(null);
		expect(tidalLinkKind('https://tidal.com@evil.example/album/1')).toBe(null);
		expect(tidalLinkKind('https://tidal.com./album/1')).toBe(null);
		expect(tidalLinkKind('not a link')).toBe(null);
	});
});

describe('openedHref and markedId', () => {
	it('carries the song the link named, as the album page reads it', () => {
		expect(openedHref('/album/stash.tidal/td%3A7', null)).toBe('/album/stash.tidal/td%3A7');
		expect(openedHref('/album/stash.tidal/td%3A7', 'td:71')).toBe('/album/stash.tidal/td%3A7?track=td%3A71');
		expect(markedId('stash.tidal', 'td:71')).toBe('td:71');
		expect(markedId('stash.tidal', '71')).toBe('td:71');
		expect(markedId('stash.tidal', 'td:0')).toBe(null);
		expect(markedId('stash.tidal', '../x')).toBe(null);
		expect(markedId('youtube', 'td:71')).toBe(null);
		expect(markedId('stash.tidal', null)).toBe(null);
	});
});
