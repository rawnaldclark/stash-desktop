import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Playlist } from '../api';
import type { Removal } from '../account/account-client';
import type { Choice, ChoicesState } from '../ui/state.svelte';

const h = vi.hoisted(() => ({
	goto: vi.fn(async (_to: string) => {}),
	removal: vi.fn(),
	reached: vi.fn(async () => true),
	deletePlaylist: vi.fn(async (_id: string) => {}),
	page: { url: { pathname: '/library' } },
	L: { playlists: [] as unknown[], folders: [] as unknown[] },
	ui: { accounts: true, offline: false, local: false, toast: vi.fn(), openChoices: vi.fn(), choices: null as unknown }
}));
vi.mock('$app/navigation', () => ({ goto: h.goto }));
vi.mock('$app/state', () => ({ page: h.page }));
vi.mock('../account/account-client', () => ({ removal: h.removal, reached: h.reached }));
vi.mock('../app', () => ({ library: { deletePlaylist: h.deletePlaylist } }));
vi.mock('../ui/state.svelte', () => ({ L: h.L, ui: h.ui }));
vi.mock('../home/pins.svelte', () => ({ pinChoices: () => [] }));
vi.mock('../community/posting.svelte', () => ({ postChoice: () => [] }));
vi.mock('./playlist-files', () => ({ importPlaylistFile: vi.fn() }));

import { playlistMenu } from './playlist-folders';

const at = { x: 1, y: 2 };
const list = (more: Partial<Playlist> = {}): Playlist => ({ id: '7', name: 'Road trip', items: [], createdAt: 100, updatedAt: 100, ...more }) as Playlist;
/** The menu opened last. */
const menu = () => h.ui.openChoices.mock.lastCall![0] as ChoicesState;
const entry = (label: string) => menu().choices.find((c) => c.label === label) as Choice;
/** Right-clicks the playlist and chooses Delete playlist; answers once the question (or the word why not) is there. */
async function chooseDelete(p: Playlist, how: Removal | Error) {
	h.L.playlists = [p];
	h.removal.mockImplementation(async () => {
		if (how instanceof Error) throw how;
		return how;
	});
	playlistMenu(p, at, true);
	entry('Delete playlist').run!();
	await vi.waitFor(() => expect(h.ui.openChoices.mock.calls.length + h.ui.toast.mock.calls.length).toBe(2));
}

describe('deleting a playlist from its menu', () => {
	beforeEach(() => {
		vi.clearAllMocks();
		h.reached.mockImplementation(async () => true);
		h.ui.openChoices.mockImplementation((c: unknown) => void (h.ui.choices = c));
		Object.assign(h.ui, { accounts: true, offline: false, local: false, choices: null });
		h.page.url.pathname = '/library';
	});

	it('asks first about a playlist that is only on this computer, and keeps it unless told to delete it', async () => {
		await chooseDelete(list(), { how: 'here' });
		expect(menu().title).toBe('Delete Road trip?');
		expect(menu().asks).toBe(true); // a double click on Delete playlist doesn't answer it
		expect(menu().note).toBeUndefined();
		expect(menu().choices.map((c) => c.label)).toEqual(['Keep it', 'Delete this playlist']);
		entry('Keep it').run!();
		expect(h.deletePlaylist).not.toHaveBeenCalled();
		entry('Delete this playlist').run!();
		await vi.waitFor(() => expect(h.ui.toast).toHaveBeenCalledWith('Deleted Road trip'));
		expect(h.deletePlaylist).toHaveBeenCalledExactlyOnceWith('7');
		expect(h.goto).not.toHaveBeenCalled();
	});

	it('says that it goes from every device, also while the window shows no account (My own music files)', async () => {
		Object.assign(h.ui, { accounts: false, offline: true, local: true });
		await chooseDelete(list(), { how: 'allDevices', send: true });
		expect(menu().choices.map((c) => c.label)).toEqual(['Keep it', 'Delete on all devices']);
		expect(menu().note).toBe('Deletes it on every device signed in to your Stash. Stash is set to My own music files, so your other devices keep it until you change that.');
		expect(h.deletePlaylist).not.toHaveBeenCalled();
		vi.clearAllMocks();
		await chooseDelete(list({ followed: true }), { how: 'allDevices', send: true });
		expect(menu().choices.map((c) => c.label)).toEqual(['Keep it', 'Unfollow on all devices']);
	});

	it('adds that the other devices keep it for now, once the network turns out not to be there', async () => {
		const all = 'Deletes it on every device signed in to your Stash.';
		let hear!: (there: boolean) => void;
		h.reached.mockImplementation(() => new Promise((r) => (hear = r)));
		await chooseDelete(list(), { how: 'allDevices', send: true });
		const first = menu();
		expect(first.note).toBe(all); // the question doesn't wait for it
		await vi.waitFor(() => expect(h.reached).toHaveBeenCalledOnce());
		hear(false);
		await vi.waitFor(() => expect(menu()).not.toBe(first)); // the menu shows a new object only (`$state.raw`)
		expect(menu()).toEqual({ ...first, note: `${all} Stash can’t reach your other devices right now, so they keep it until it’s back online.` });

		// Reached, or not told: nothing to add. A menu opened since isn't touched.
		vi.clearAllMocks();
		await chooseDelete(list(), { how: 'allDevices', send: true });
		await vi.waitFor(() => expect(h.reached).toHaveBeenCalledOnce());
		const other = { label: 'Another menu' };
		h.ui.choices = other;
		hear(false);
		await Promise.resolve();
		expect(other).toEqual({ label: 'Another menu' });
		expect(menu().note).toBe(all);
		for (const answer of [async () => true, async () => Promise.reject(new Error('not answering'))]) {
			vi.clearAllMocks();
			h.reached.mockImplementation(answer);
			await chooseDelete(list(), { how: 'allDevices', send: true });
			await vi.waitFor(() => expect(h.reached).toHaveBeenCalledOnce());
			await new Promise((r) => setTimeout(r));
			expect(menu().note).toBe(all);
		}
	});

	it('asks the network only where a delete goes to other devices, and Stash is set to work online', async () => {
		await chooseDelete(list(), { how: 'here' });
		vi.clearAllMocks();
		await chooseDelete(list(), { how: 'allDevices', send: false });
		vi.clearAllMocks();
		h.ui.offline = true;
		await chooseDelete(list(), { how: 'allDevices', send: true });
		await new Promise((r) => setTimeout(r));
		expect(h.reached).not.toHaveBeenCalled();
	});

	it('deletes nothing while the computer catches up, or when it can’t be told where the playlist goes from', async () => {
		await chooseDelete(list(), { how: 'notYet', message: 'Still catching up.' });
		expect(h.ui.toast).toHaveBeenLastCalledWith('Still catching up.');
		vi.clearAllMocks();
		await chooseDelete(list(), new Error('not answering'));
		expect(h.ui.toast).toHaveBeenLastCalledWith('Could not check sync status. Try again.');
		expect(h.deletePlaylist).not.toHaveBeenCalled();
	});

	it('leaves the playlist’s own page once it is deleted', async () => {
		h.page.url.pathname = '/playlist/7';
		await chooseDelete(list(), { how: 'here' });
		entry('Delete this playlist').run!();
		await vi.waitFor(() => expect(h.goto).toHaveBeenCalledWith('/library?tab=playlists'));
	});

	it('isn’t in the folder button’s menu', () => {
		playlistMenu(list(), at);
		expect(entry('Delete playlist')).toBeUndefined();
	});
});
