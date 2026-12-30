import { describe, expect, it, vi } from 'vitest';
import { closeTop } from './back';

type Open = Parameters<typeof closeTop>[0];
const dialog = (refuses = false) => ({ dispatchEvent: vi.fn((e: Event) => (refuses && e.preventDefault(), !e.defaultPrevented)), close: vi.fn() });
const ui = (o: Record<string, unknown> = {}) => ({ menu: null, choices: null, palette: false, keys: false, smart: null, editing: null, deleting: null, filling: false, posting: false, sheet: false, sheetMode: false, ...o }) as unknown as Open;

describe('Back with something open over the page', () => {
	it('closes the dialog on top, as Escape does, and nothing under it', () => {
		const [under, top, u] = [dialog(), dialog(), ui({ sheet: true, sheetMode: true })];
		expect(closeTop(u, [under, top])).toBe(true);
		expect(top.dispatchEvent.mock.calls[0]![0].type).toBe('cancel');
		expect(top.close).toHaveBeenCalledOnce();
		expect(under.close).not.toHaveBeenCalled();
		expect(u.sheet).toBe(true);
	});
	it('leaves a dialog that takes Escape itself to close itself, or stay', () => {
		const d = dialog(true);
		expect(closeTop(ui(), [d])).toBe(true); // Back is used up either way: the page behind it doesn't change
		expect(d.close).not.toHaveBeenCalled();
	});
	it('then a menu, the palette or the keys, then the Up next sheet, one at a time', () => {
		const u = ui({ menu: {}, palette: true, sheet: true, sheetMode: true });
		expect(closeTop(u, [])).toBe(true);
		expect(u).toMatchObject({ menu: null, palette: true, sheet: true });
		expect(closeTop(u, [])).toBe(true);
		expect(u).toMatchObject({ palette: false, sheet: true });
		expect(closeTop(u, [])).toBe(true);
		expect(u.sheet).toBe(false);
		expect(closeTop(u, [])).toBe(false);
	});
	it('never throws away what is being edited, nor leaves the page under it', () => {
		for (const open of ['smart', 'editing', 'deleting', 'filling', 'posting']) {
			const u = ui({ [open]: { ids: [1] } });
			expect(closeTop(u, [])).toBe(true);
			expect(u).toMatchObject({ [open]: { ids: [1] } });
		}
	});
	it('gives the focus back to what opened the menu, when that is still there', () => {
		const from = (isConnected: boolean) => ({ isConnected, focus: vi.fn() });
		const [here, gone] = [from(true), from(false)];
		expect(closeTop(ui({ menu: { anchor: here } } as never), [])).toBe(true);
		expect(closeTop(ui({ choices: { anchor: gone } } as never), [])).toBe(true);
		expect(here.focus).toHaveBeenCalledOnce();
		expect(gone.focus).not.toHaveBeenCalled();
	});
	it('is Back’s own business when nothing is open, or Up next is docked beside the page', () => {
		expect(closeTop(ui(), [])).toBe(false);
		expect(closeTop(ui({ sheet: true }), [])).toBe(false);
	});
});
