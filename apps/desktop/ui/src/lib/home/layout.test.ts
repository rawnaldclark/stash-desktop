import { describe, expect, it } from 'vitest';
import { isDefault, moved, readLayout, resolveOrder, shown } from './layout';
import { LOCAL_SECTIONS, SECTIONS } from './sections';

const KNOWN = ['a', 'b', 'c', 'd'] as const;
type K = (typeof KNOWN)[number];

describe('Home’s layout', () => {
	it('is the default with nothing kept, or with something that can’t be read', () => {
		for (const raw of [null, '', '{', 'null', '[]', '7', '"x"', '{"order":7,"hidden":{}}', '{"order":[null,3]}']) {
			const l = readLayout<K>(raw, KNOWN);
			expect(l).toEqual({ order: ['a', 'b', 'c', 'd'], hidden: [] });
			expect(isDefault(l, KNOWN)).toBe(true);
		}
	});

	it('reads back what was kept', () => {
		const l = shown(moved(readLayout<K>(null, KNOWN), 3, 0), 'b', false);
		expect(l).toEqual({ order: ['d', 'a', 'b', 'c'], hidden: ['b'] });
		expect(readLayout<K>(JSON.stringify(l), KNOWN)).toEqual(l);
		expect(isDefault(l, KNOWN)).toBe(false);
	});

	it('drops a section this build doesn’t have, and one named twice', () => {
		expect(resolveOrder<K>(['d', 'gone', 'a', 'd', 'c', 'b'], KNOWN)).toEqual(['d', 'a', 'c', 'b']);
		expect(readLayout<K>('{"order":["d"],"hidden":["gone","a"]}', KNOWN).hidden).toEqual(['a']);
	});

	it('puts a section that is new after the one it follows by default, wherever that one is', () => {
		expect(resolveOrder<K>(['d', 'b', 'a'], KNOWN)).toEqual(['d', 'b', 'c', 'a']);
		expect(resolveOrder<K>(['d', 'c', 'b'], KNOWN)).toEqual(['a', 'd', 'c', 'b']);
		// two new ones in a row stay together
		expect(resolveOrder<K>(['d', 'a'], KNOWN)).toEqual(['d', 'a', 'b', 'c']);
		expect(resolveOrder<K>([], KNOWN)).toEqual(['a', 'b', 'c', 'd']);
	});

	it('moves one section and leaves the rest in their order', () => {
		const l = readLayout<K>(null, KNOWN);
		expect(moved(l, 0, 2).order).toEqual(['b', 'c', 'a', 'd']);
		expect(moved(l, 2, 0).order).toEqual(['c', 'a', 'b', 'd']);
		expect(moved(l, 1, 1).order).toEqual(l.order);
		expect(moved(l, 9, 0)).toBe(l);
	});

	it('hides and shows a section where it is, once', () => {
		const l = readLayout<K>(null, KNOWN);
		const off = shown(shown(l, 'c', false), 'c', false);
		expect(off).toEqual({ order: l.order, hidden: ['c'] });
		expect(isDefault(shown(off, 'c', true), KNOWN)).toBe(true);
	});

	it('names every section of both Homes once', () => {
		for (const list of [SECTIONS, LOCAL_SECTIONS]) {
			expect(new Set(list.map((s) => s.key)).size).toBe(list.length);
			expect(list.every((s) => s.name)).toBe(true);
		}
	});
});
