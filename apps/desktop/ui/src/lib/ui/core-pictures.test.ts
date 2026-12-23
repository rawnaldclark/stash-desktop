import { parse } from 'svelte/compiler';
import { describe, expect, it } from 'vitest';

/**
 * A picture of the core's is asked for with `crossorigin`, so that it names the page (its Origin): the window is another origin than
 * the core, and the core answers no picture that says it is for another site and not whose. On Windows a plain <img> names the page
 * all the same, by its Referer. On Mac and Linux it names nothing (the page is at tauri://localhost, no web address), and the core
 * refused it: every artist page there was without its photo (12-22).
 */
const sources = import.meta.glob('/src/**/*.svelte', { query: '?raw', import: 'default', eager: true }) as Record<string, string>;

/**
 * The pictures that are not the core's: a song in a session's room brings its cover's own address on the web, and it is asked for
 * there, as any page asks.
 */
const FROM_THE_WEB = /^src\/lib\/sessions\/(BoothPanel|RoomPanel|RoomFull)\.svelte: src=\{(r\.)?track\.art\}$|^src\/lib\/sessions\/RoomFull\.svelte: src=\{next\.art\}$/;

type Element = { type: string; name: string; attributes: { type: string; name?: string; start: number; end: number }[] };

/** Every <img> in a component's markup. */
function imagesOf(markup: string): Element[] {
	const found: Element[] = [];
	const walk = (node: unknown): void => {
		if (!node || typeof node !== 'object') return;
		const el = node as Element;
		if (el.type === 'RegularElement' && el.name === 'img') found.push(el);
		for (const child of Object.values(node)) walk(child);
	};
	walk(parse(markup, { modern: true }).fragment);
	return found;
}

describe("the core's pictures", () => {
	it('are asked for with crossorigin, by every component that draws one', () => {
		let seen = 0;
		const unnamed: string[] = [];
		for (const [path, markup] of Object.entries(sources)) {
			for (const img of imagesOf(markup)) {
				seen++;
				if (img.attributes.some((a) => a.name === 'crossorigin')) continue;
				const src = img.attributes.find((a) => a.name === 'src');
				unnamed.push(`${path.slice(1)}: ${src ? markup.slice(src.start, src.end) : 'no src'}`);
			}
		}
		expect(seen).toBeGreaterThan(15);
		expect(unnamed.filter((at) => !FROM_THE_WEB.test(at))).toEqual([]);
	});

	it('are never drawn by a style, which cannot name the page', () => {
		const drawn = Object.entries(sources).flatMap(([path, markup]) => [...markup.matchAll(/url\(\s*['"]?\s*(?:\{|\$\{)[^)]*\)/g)].map((m) => `${path.slice(1)}: ${m[0]}`));
		// The full-screen room's backdrop is the song's cover, from the web too.
		expect(drawn).toEqual(["src/lib/sessions/RoomFull.svelte: url('{track?.art ?? ''}')"]);
	});
});
