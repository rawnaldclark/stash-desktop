/**
 * Home's layout in the window: the order of its sections and the hidden ones, kept in this window's localStorage as Home's pins are
 * (pins.svelte.ts), so it belongs to this computer. The Home of local files only has a layout of its own. Community is hidden through
 * the switch it already has (community/home.svelte.ts, kept by the core), never here, so Settings › General, the menu on Home and the
 * layout sheet always agree.
 */
import { LS } from '../ui/state.svelte';
import { isDefault, moved, readLayout, shown, type HomeLayout } from './layout';
import { LOCAL_SECTIONS, SECTIONS, type HomeSection, type LocalSection, type Section } from './sections';

export const LAYOUT_KEY = 'stash.home.layout';
export const LOCAL_LAYOUT_KEY = 'stash.home.layout.local';

export class Layout<K extends string> {
	private known: readonly K[];
	v = $state.raw<HomeLayout<K>>({ order: [], hidden: [] });

	constructor(
		private key: string,
		readonly sections: readonly (Section & { key: K })[]
	) {
		this.known = sections.map((s) => s.key);
		this.v = readLayout(LS.get(key), this.known);
	}

	/** The sections Home shows, in order. */
	get shown(): K[] {
		return this.v.order.filter((k) => !this.v.hidden.includes(k));
	}
	get isDefault(): boolean {
		return isDefault(this.v, this.known);
	}
	move(from: number, to: number) {
		this.keep(moved(this.v, from, to));
	}
	show(key: K, on: boolean) {
		this.keep(shown(this.v, key, on));
	}
	/** Every section shown again, in its usual place. */
	reset() {
		this.keep({ order: this.known, hidden: [] });
	}
	private keep(v: HomeLayout<K>) {
		this.v = v;
		if (this.isDefault) LS.del(this.key);
		else LS.set(this.key, JSON.stringify(v));
	}
}
export const homeLayout = new Layout<HomeSection>(LAYOUT_KEY, SECTIONS);
export const localLayout = new Layout<LocalSection>(LOCAL_LAYOUT_KEY, LOCAL_SECTIONS);
