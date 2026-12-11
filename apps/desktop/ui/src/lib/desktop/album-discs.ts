/**
 * The disc headings of an album page. An album of one disc has none; an album of several heads each disc ("Disc 2") at its
 * first song. `volumes` are the songs' discs in the page's order (undefined: the source did not say).
 *
 * Returns, for each song, the disc number to head it with, or null.
 */
export function discHeads(volumes: (number | undefined)[], volumeCount: number | undefined): (number | null)[] {
	if (!volumeCount || volumeCount < 2) return volumes.map(() => null);
	let last: number | undefined;
	return volumes.map((v) => {
		const disc = v && v >= 1 ? v : last ?? 1;
		const head = disc !== last ? disc : null;
		last = disc;
		return head;
	});
}

/**
 * The words a failed album page may show besides its usual line: only Tidal's, which the core wrote for the listener (not
 * in your region, busy, not added). Any other source's failure keeps the usual line, never a raw error.
 */
export function failureWords(sourceId: string, status: number | undefined, message: string): string {
	return sourceId === 'stash.tidal' && status !== undefined && status !== 404 && status < 600 && message.length <= 300 ? message : '';
}

/** The number a song shows on an album page: its own number on its disc, else its place in the list. */
export const songNumber = (trackNumber: number | undefined, at: number): number => (trackNumber && trackNumber >= 1 ? trackNumber : at + 1);

/** The line under a list that holds only the first songs of an album, or nothing when it holds them all. */
export function partialNote(shown: number, trackCount: number | undefined, complete: boolean | undefined): string {
	if (complete !== false) return '';
	return trackCount && trackCount > shown ? `The first ${shown} of ${trackCount} songs of this album are shown.` : `Only the first ${shown} songs of this album are shown.`;
}
