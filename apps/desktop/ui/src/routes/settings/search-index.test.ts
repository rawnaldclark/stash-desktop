import { describe, expect, it } from 'vitest';
import { CAT_NAMES, ENTRIES, hrefOf, search, shown, type Cat, type Ctx } from './search-index';

/** The files each category is drawn from (+page.svelte holds the headings and the General row). */
const FILES: Record<Cat, string[]> = {
	stash: ['./YourStash.svelte'],
	general: ['./GeneralCommunity.svelte'],
	phone: ['../../lib/desktop/YourPhone.svelte'],
	sound: ['./Sound.svelte'],
	playback: ['./Playback.svelte', '../../lib/desktop/Blocked.svelte'],
	sources: ['./Sources.svelte'],
	library: ['./Library.svelte'],
	scrobbling: ['./DiscordStatus.svelte'],
	shortcuts: ['../../lib/desktop/Shortcuts.svelte'],
	appearance: ['./Appearance.svelte'],
	about: ['./FromStash.svelte']
};
const pages = import.meta.glob(['./*.svelte', '../../lib/desktop/{YourPhone,Blocked,Shortcuts}.svelte'], { query: '?raw', import: 'default', eager: true }) as Record<string, string>;
const read = (f: string) => pages[f] ?? '';
const all: Ctx = { online: true, accounts: true, signedIn: true, sound: true, outputs: true, tuning: true, radio: true, shortcuts: true, room: true, window: true, discord: true };
const off = Object.fromEntries(Object.keys(all).map((k) => [k, false])) as Ctx;

describe('settings search index', () => {
	it('leads every entry to an id that is on its page', () => {
		expect(Object.keys(pages).length).toBeGreaterThan(8);
		for (const e of ENTRIES) {
			const src = [...FILES[e.cat], './+page.svelte'].map(read).join('\n');
			expect(src.includes(` id="${e.target}"`), `${e.cat} › ${e.label}: id "${e.target}" is not on its page`).toBe(true);
		}
	});
	it('has a name, a line and words for each, and no entry twice', () => {
		const seen = new Set<string>();
		for (const e of ENTRIES) {
			expect(e.label.length).toBeGreaterThan(0);
			expect(e.desc.length).toBeGreaterThan(0);
			expect(e.keywords.length).toBeGreaterThan(0);
			expect(CAT_NAMES[e.cat]).toBeTruthy();
			const k = `${e.cat}#${e.target}#${e.label}`;
			expect(seen.has(k)).toBe(false);
			seen.add(k);
		}
	});
	it('finds a setting by its name, a synonym and its line', () => {
		expect(search('equalizer', ENTRIES)[0].target).toBe('eq-l');
		expect(search('bass', ENTRIES)[0].target).toBe('eq-l');
		expect(search('432', ENTRIES)[0].target).toBe('tune-l');
		expect(search('replaygain', ENTRIES)[0].target).toBe('rg-l');
		expect(search('oled', ENTRIES)[0].target).toBe('bk-l');
		expect(search('edit home', ENTRIES)[0].target).toBe('hl-l');
		expect(search('home layout', ENTRIES)[0].target).toBe('hl-l');
		expect(search('dark mode', ENTRIES)[0].target).toBe('th-l');
		expect(search('lastfm', ENTRIES).map((e) => e.cat)).toContain('scrobbling');
		expect(search('rich presence', ENTRIES)[0].target).toBe('dc-l');
		expect(search('headphon', ENTRIES).map((e) => e.target)).toContain('corr-l');
		expect(search('m3u', ENTRIES)[0].target).toBe('m3u-l');
		expect(search('  ', ENTRIES)).toEqual([]);
		expect(search('zzzzqq', ENTRIES)).toEqual([]);
	});
	it('needs every word, and ranks a name above a line', () => {
		expect(search('theme dark', ENTRIES)[0].target).toBe('th-l');
		expect(search('theme submarine', ENTRIES)).toEqual([]);
		const r = search('tray', ENTRIES);
		expect(r[0].target).toBe('tray-l');
	});
	it('hides what the mode or the account takes away', () => {
		const local = { ...all, online: false, accounts: false, signedIn: false, shortcuts: false };
		const t = (c: Ctx) => shown(c).map((e) => e.target);
		expect(t(local)).not.toContain('addons');
		expect(t(local)).not.toContain('st-pw');
		expect(t(local)).not.toContain('phone-remote');
		expect(t(local)).not.toContain('sk-l');
		expect(t(local)).toContain('folders-l');
		expect(t(local)).not.toContain('dc-l');
		expect(t({ ...all, discord: false })).not.toContain('dc-l');
		expect(t(all)).toContain('dc-l');
		expect(t({ ...all, signedIn: false })).not.toContain('st-pw');
		expect(t({ ...all, signedIn: false })).toContain('set-title');
		expect(t(off)).toContain('how-l');
		expect(t(off)).not.toContain('eq-l');
		expect(t(all).length).toBe(ENTRIES.length);
	});
	it('links to its category and row', () => {
		expect(hrefOf(ENTRIES.find((e) => e.target === 'eq-l')!)).toBe('/settings?c=sound#eq-l');
	});
});
