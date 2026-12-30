import { afterEach, beforeEach, expect, it, vi } from 'vitest';

/** The page as the module reads it: a document that may be hidden, and the window's own word. */
const page = { doc: Object.assign(new EventTarget(), { hidden: false }), win: Object.assign(new EventTarget(), {}) as EventTarget & { __STASH_SHOWN__?: boolean } };
beforeEach(() => {
	vi.resetModules();
	page.doc = Object.assign(new EventTarget(), { hidden: false });
	page.win = new EventTarget();
	vi.stubGlobal('document', page.doc);
	vi.stubGlobal('window', page.win);
});
afterEach(() => vi.unstubAllGlobals());

it('a window minimized or put in the tray is not seen, though its page is never told it is hidden', async () => {
	const { shown } = await import('./shown.svelte');
	expect(shown.now).toBe(true);
	page.win.__STASH_SHOWN__ = false;
	page.win.dispatchEvent(new Event('stash-shown'));
	expect(shown.now).toBe(false);
	page.win.__STASH_SHOWN__ = true;
	page.win.dispatchEvent(new Event('stash-shown'));
	expect(shown.now).toBe(true);
});

it('a page that is told goes by that, and by both at once', async () => {
	const { shown } = await import('./shown.svelte');
	page.doc.hidden = true;
	page.doc.dispatchEvent(new Event('visibilitychange'));
	expect(shown.now).toBe(false);
	page.win.__STASH_SHOWN__ = true;
	page.win.dispatchEvent(new Event('stash-shown'));
	expect(shown.now).toBe(false);
	page.doc.hidden = false;
	page.doc.dispatchEvent(new Event('visibilitychange'));
	expect(shown.now).toBe(true);
});
