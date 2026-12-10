/**
 * Home's pins in the window: the list (kept in this window's localStorage, as the sidebar's open groups are), what pinning
 * says, the album names and covers the grid asks for, and the one-entry menu that pins from a right-click.
 * The rules are in pins.ts.
 */
import { browse } from '../app';
import { Refused } from '../core';
import type { Choice, ChoicesState } from '../ui/state.svelte';
import { LS, ui } from '../ui/state.svelte';
import { MAX_PINS, PINS_KEY, SIDE_PINS_KEY, addPin, isPinned, movePin, parsePins, pinKey, removePin, serializePins, type AlbumMeta, type PinRef } from './pins';

/** An album the grid asked about: its name and cover, 'gone' when its source says there is none, 'failed' when it could not be read (this run). */
type AlbumState = AlbumMeta | 'loading' | 'gone' | 'failed';

/** One list of pins: Home's grid, or the sidebar's rows. `where` is how its toasts name the place ("Home", "the sidebar"). */
class Pins {
	list = $state<PinRef[]>([]);
	/** Album names and covers, by pin key. Not stored: asked of the source, once per run. */
	private albums = $state<Record<string, AlbumState>>({});

	constructor(
		private key: string,
		private where: string
	) {
		this.list = parsePins(LS.get(key));
	}

	private keep(next: PinRef[]) {
		this.list = next;
		LS.set(this.key, serializePins(next));
	}

	has(r: PinRef): boolean {
		return isPinned(this.list, r);
	}

	/** Pins, or unpins; the toast says which. `meta`: what the caller already knows of an album (so its tile has a cover at once). */
	toggle(r: PinRef, meta?: AlbumMeta) {
		if (this.has(r)) {
			this.keep(removePin(this.list, r));
			ui.toast(`Removed from ${this.where}`);
			return;
		}
		if (this.list.length >= MAX_PINS) {
			ui.toast(`${this.where[0].toUpperCase()}${this.where.slice(1)} is full. Unpin something first.`);
			return;
		}
		if (meta && r.kind === 'album' && this.albums[pinKey(r)] === undefined) this.albums[pinKey(r)] = meta;
		this.keep(addPin(this.list, r));
		ui.toast(`Pinned to ${this.where}`);
	}

	/** One pin to another place in the list. */
	move(from: number, to: number) {
		this.keep(movePin(this.list, from, to));
	}

	/** An album's name and cover, or undefined while it is not known (or never will be: gone, failed). */
	album(source: string, id: string): AlbumMeta | undefined {
		const a = this.albums[pinKey({ kind: 'album', source, id })];
		return a && typeof a === 'object' ? a : undefined;
	}

	/** Asks the source for every pinned album not asked about yet (call from an effect). */
	loadAlbums() {
		for (const r of this.list) {
			if (r.kind !== 'album') continue;
			const key = pinKey(r);
			if (this.albums[key] !== undefined) continue;
			this.albums[key] = 'loading';
			void browse.album(r.source, r.id).then(
				(a) => (this.albums[key] = { title: a.title, artist: a.artist, ...(a.artwork?.length ? { artwork: a.artwork } : {}) }),
				(e) => (this.albums[key] = e instanceof Refused && e.status === 404 ? 'gone' : 'failed')
			);
		}
	}
}
/** Home's grid. */
export const H = new Pins(PINS_KEY, 'Home');
/** The sidebar's rows. */
export const S = new Pins(SIDE_PINS_KEY, 'the sidebar');

/** The menu entry that pins, or unpins, something: for the playlist and album menus. */
export function pinChoice(r: PinRef, meta?: AlbumMeta): Choice {
	const on = H.has(r);
	return { icon: 'push_pin', label: on ? 'Unpin from Home' : 'Pin to Home', run: () => H.toggle(r, meta) };
}

/** The same for the sidebar. */
export function sidePinChoice(r: PinRef, meta?: AlbumMeta): Choice {
	const on = S.has(r);
	return { icon: 'push_pin', label: on ? 'Unpin from the sidebar' : 'Pin to the sidebar', run: () => S.toggle(r, meta) };
}

/** Both entries. The Liked songs are always in the sidebar, so they are only offered Home. */
export const pinChoices = (r: PinRef, meta?: AlbumMeta): Choice[] => (r.kind === 'liked' ? [pinChoice(r, meta)] : [pinChoice(r, meta), sidePinChoice(r, meta)]);

/** A right-click menu with only the pin entries (Liked songs, an album card): `at` is where it opens. */
export function pinMenu(r: PinRef, name: string, at: Pick<ChoicesState, 'x' | 'y' | 'anchor'>, meta?: AlbumMeta): void {
	ui.openChoices({ ...at, label: `Options for ${name}`, choices: pinChoices(r, meta) });
}
