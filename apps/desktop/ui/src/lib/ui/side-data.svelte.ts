/**
 * The sidebar's albums and artists (the whole library's, as Library › Albums and Artists list them). There can be thousands,
 * so they are read only when the sidebar needs them (the Albums or Artists chip, a search, Recently added for artists), then
 * kept for the run; read again once the library changed under them (an import, a scan), the old ones shown meanwhile.
 */
import * as core from '../core';

/** Artists come a page at a time: the core's largest. */
const ARTIST_PAGE = 500;

class SideData {
	albums = $state.raw<core.AlbumCard[] | null>(null);
	artists = $state.raw<core.ArtistRow[] | null>(null);
	/** Why the last read failed (said under the list), until the next one. */
	failed = $state<string | null>(null);
	/** What the lists in hand answer: `here|generation` (only files on this computer, and the library's change count). */
	private albumsFor: string | null = null;
	private artistsFor: string | null = null;

	/** Reads every album, unless what is in hand answers the same question. */
	loadAlbums(here: boolean, generation: number): void {
		const tag = `${here}|${generation}`;
		if (this.albumsFor === tag) return;
		this.albumsFor = tag;
		core.albumCards(here).then(
			(rows) => {
				if (this.albumsFor !== tag) return;
				this.albums = rows;
				this.failed = null;
			},
			(e) => {
				if (this.albumsFor !== tag) return;
				this.albumsFor = null;
				this.failed = core.said(e);
			}
		);
	}

	/** Reads every artist, a page at a time, unless what is in hand answers the same question. */
	loadArtists(here: boolean, generation: number): void {
		const tag = `${here}|${generation}`;
		if (this.artistsFor === tag) return;
		this.artistsFor = tag;
		void (async () => {
			const all: core.ArtistRow[] = [];
			try {
				for (;;) {
					const page = await core.artistsAt(all.length, ARTIST_PAGE, undefined, here);
					if (this.artistsFor !== tag) return;
					all.push(...page);
					if (page.length < ARTIST_PAGE) break;
				}
				this.artists = all;
				this.failed = null;
			} catch (e) {
				if (this.artistsFor !== tag) return;
				this.artistsFor = null;
				this.failed = core.said(e);
			}
		})();
	}
}

export const SD = new SideData();
