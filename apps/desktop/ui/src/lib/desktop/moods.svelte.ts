// YouTube Music's moods and genres in the window (moods.ts keeps them): the tiles the Search page shows, their covers, and the
// listener's switch for them (Settings › Appearance).

import * as core from '../core';
import { LS, ui } from '../ui/state.svelte';
import { MoodBook } from './moods';
import { T } from './youtube.svelte';

/** The switch, kept on this computer: the tiles show unless it was turned off. */
export const MOODS_OFF_KEY = 'stash.moods.off';
/** A tile whose covers did not come is not asked about again before this. */
const COVER_RETRY_MS = 10 * 60 * 1000;

const book = new MoodBook(LS, { moods: core.tubeMoods, mood: core.tubeMood });

class MoodTiles {
	tiles = $state.raw<core.TubeMoods>(book.saved());
	covers = $state.raw<Record<string, string[]>>(book.savedCovers());
	#off = $state(LS.get(MOODS_OFF_KEY) === '1');
	/** How far down the Search page was when a tile was opened: Back lands there again. */
	at: number | null = null;
	#onScreen = new Set<string>();
	#asked = new Set<string>();
	#failed = new Map<string, number>();

	/** The listener wants the tiles on Search. */
	get shown(): boolean {
		return !this.#off;
	}
	show(on: boolean) {
		this.#off = !on;
		if (on) LS.del(MOODS_OFF_KEY);
		else LS.set(MOODS_OFF_KEY, '1');
	}

	/** They can be shown: they are YouTube Music's, so it has to be one of the sources, and Stash online. */
	get on(): boolean {
		return this.shown && T.on && !ui.offline && !ui.local;
	}
	get any(): boolean {
		return this.on && this.tiles.moods.length + this.tiles.genres.length > 0;
	}

	async load(): Promise<void> {
		if (this.on) this.tiles = await book.tiles();
	}

	/** The page a tile opens (it brings the tile's covers too). */
	async page(params: string): Promise<core.TubeMood> {
		const page = await book.page(params);
		this.covers = book.savedCovers();
		return page;
	}

	/** The tiles on screen now: theirs are the covers that are read. None when the page is left. */
	look(params: string[]) {
		this.#onScreen = new Set(params);
		for (const p of params) {
			if (this.#asked.has(p) || Date.now() - (this.#failed.get(p) ?? 0) < COVER_RETRY_MS) continue;
			this.#asked.add(p);
			let left = false;
			void book
				.covers(p, () => !(left = !this.on || !this.#onScreen.has(p)))
				.then((urls) => {
					if (urls) this.covers = book.savedCovers();
					else if (!left) this.#failed.set(p, Date.now());
				})
				.finally(() => this.#asked.delete(p));
		}
	}
}

export const MT = new MoodTiles();
