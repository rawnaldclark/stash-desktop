import { describe, expect, it } from 'vitest';
import { discHeads, failureWords, partialNote, songNumber } from './album-discs';

describe('discHeads', () => {
	it('heads nothing on a one-disc album, whatever the songs say', () => {
		expect(discHeads([1, 1, 1], 1)).toEqual([null, null, null]);
		expect(discHeads([undefined, undefined], undefined)).toEqual([null, null]);
	});
	it('heads each disc at its first song on a two-disc album', () => {
		expect(discHeads([1, 1, 2, 2, 2], 2)).toEqual([1, null, 2, null, null]);
	});
	it('heads the first disc even when the songs name no disc, and carries a disc over songs without one', () => {
		expect(discHeads([undefined, undefined, 2, undefined], 2)).toEqual([1, null, 2, null]);
	});
	it('heads a disc again where the order returns to it', () => {
		expect(discHeads([1, 2, 1], 2)).toEqual([1, 2, 1]);
		expect(discHeads([], 3)).toEqual([]);
	});
});

describe('songNumber', () => {
	it('is the number on the disc, else the place in the list', () => {
		expect(songNumber(3, 0)).toBe(3);
		expect(songNumber(undefined, 4)).toBe(5);
		expect(songNumber(0, 1)).toBe(2);
	});
});

describe('failureWords', () => {
	it('shows the core words for Tidal, except for an album that is not there', () => {
		expect(failureWords('stash.tidal', 451, 'That album is not available in your region.')).toBe('That album is not available in your region.');
		expect(failureWords('stash.tidal', 424, "Stash's Tidal is switched off.")).toBe("Stash's Tidal is switched off.");
		expect(failureWords('stash.tidal', 404, 'Tidal does not have that album.')).toBe('');
	});
	it('keeps the usual line for every other source, whatever the error says', () => {
		expect(failureWords('youtube', 500, 'thread panicked at src/youtube.rs:12: called `Result::unwrap()`')).toBe('');
		expect(failureWords('library', 502, 'x')).toBe('');
		expect(failureWords('stash.tidal', undefined, 'x')).toBe('');
	});
});

describe('partialNote', () => {
	it('is silent for a whole album and says how many of how many otherwise', () => {
		expect(partialNote(12, 12, true)).toBe('');
		expect(partialNote(12, undefined, undefined)).toBe('');
		expect(partialNote(200, 250, false)).toBe('The first 200 of 250 songs of this album are shown.');
		expect(partialNote(200, undefined, false)).toBe('Only the first 200 songs of this album are shown.');
	});
});
