/**
 * Playlist folders in the window: the menus of a playlist and of a folder, and what they do. A folder holds playlists
 * (the sidebar folds it shut or open; Library › Playlists opens it), and deleting one keeps its playlists.
 */
import { importPlaylistFile } from './playlist-files';
import { goto } from '$app/navigation';
import { page } from '$app/state';
import { reached, removal } from '../account/account-client';
import { removalLine, removalWait } from '../account/words';
import { library } from '../app';
import type { Playlist, PlaylistFolder } from '../api';
import { L, ui, type Choice } from '../ui/state.svelte';
import { pinChoices } from '../home/pins.svelte';
import { postChoice } from '../community/posting.svelte';

/** Where a menu opens: a point, and the element focus goes back to. */
export type At = { x: number; y: number; anchor?: HTMLElement | null; up?: boolean };

/** Under a button. */
export function under(el: HTMLElement): At {
	const r = el.getBoundingClientRect();
	return { x: r.left, y: r.bottom + 4, anchor: el };
}
/** Where a right-click (or the menu key, which names no point) opened it. */
export function atEvent(e: MouseEvent): At {
	const el = e.currentTarget instanceof HTMLElement ? e.currentTarget : null;
	if ((e.clientX || e.clientY) || !el) return { x: e.clientX, y: e.clientY, anchor: el };
	return under(el);
}

export const folderHref = (id: number) => `/library?tab=playlists&folder=${id}`;
/** "3 playlists". */
export const playlistsWord = (n: number) => (n === 1 ? '1 playlist' : `${n} playlists`);

/** Puts a playlist in a folder (or, null, out of any), saying so when `say`. */
export function moveTo(p: Pick<Playlist, 'id' | 'name' | 'folder'>, folder: number | null, say = true): void {
	if ((p.folder ?? null) === folder) return;
	const into = folder === null ? undefined : L.folders.find((f) => f.id === folder)?.name;
	void library.moveToFolder(p.id, folder).then(
		() => say && ui.toast(into ? `Moved ${p.name} to ${into}` : `${p.name} is out of its folder`),
		() => {}
	);
}

/** Deletes a playlist from its menu, without leaving another playlist's page, once the listener says so: it can't be undone. The
 * core is always asked first where it goes from. With Stash on the listener's own files only, the window shows no account
 * (`ui.accounts`), but a delete there still goes to every device signed in to it. */
async function deleteFromMenu(p: Playlist, at: At): Promise<void> {
	async function remove() {
		if (!L.playlists.some((x) => x.id === p.id && x.createdAt === p.createdAt)) return;
		try {
			await library.deletePlaylist(p.id);
			ui.toast(`Deleted ${p.name}`);
			if (page.url.pathname === `/playlist/${p.id}`) await goto('/library?tab=playlists');
		} catch {
			// The shell reports the core's error.
		}
	}
	const scope = await removal(p.id).catch(() => null);
	if (!scope) return ui.toast('Could not check sync status. Try again.');
	if (scope.how === 'notYet') return ui.toast(scope.message);
	const everywhere = p.followed ? 'Unfollow on all devices' : 'Delete on all devices';
	const said = (there: boolean) => [removalLine(scope, !!p.followed), removalWait(scope, ui, there)].filter(Boolean).join(' ') || undefined;
	ui.openChoices({
		...at, label: `Delete ${p.name}?`, title: `Delete ${p.name}?`, note: said(true), asks: true,
		choices: [
			{ icon: 'close', label: 'Keep it', run: () => {} },
			{ icon: 'delete', label: scope.how === 'allDevices' ? everywhere : 'Delete this playlist', danger: true, run: () => void remove() }
		]
	});
	// Set to work online, and the network may still not be there: the other devices would hear of it later. Asked once the question shows.
	if (scope.how !== 'allDevices' || !scope.send || ui.offline) return;
	const asked = ui.choices;
	const there = await reached().catch(() => true);
	// Asked again with more to say: its answers have moved, so they take no press for a moment, as when it was new.
	if (!there && asked && ui.choices === asked) ui.openChoices({ ...asked, note: said(false) });
}

/** A playlist's menu: the folder it is in (or none), and a new folder for it. `pin`: with "Pin to Home" first and "Delete playlist"
 * last (a right-click's menu; the folder button's menu is only about folders). */
export function playlistMenu(p: Playlist, at: At, pin = false): void {
	const choices: Choice[] = pin ? [...pinChoices({ kind: 'playlist', id: p.id }), ...postChoice({ kind: 'playlist', id: p.id })] : [];
	choices.push(...L.folders.map((f): Choice => ({ icon: 'folder', label: f.name, checked: p.folder === f.id, run: () => moveTo(p, f.id) })));
	choices.push({ icon: 'library_music', label: 'Not in a folder', checked: !p.folder, run: () => moveTo(p, null) });
	choices.push({
		icon: 'create_new_folder',
		label: 'New folder',
		ask: {
			placeholder: 'Folder name',
			submit: 'Create',
			make: (name) => void library.createFolder(name, p.id).then(() => ui.toast(`Moved ${p.name} to ${name}`), () => {})
		}
	});
	if (pin) choices.push({ icon: 'delete', label: 'Delete playlist', danger: true, run: () => void deleteFromMenu(p, at) });
	ui.openChoices({ ...at, label: pin ? `Options for ${p.name}` : `Folder for ${p.name}`, title: pin ? p.name : 'Move to folder', choices });
}

/** A mix of Stash's: its right-click menu (pins, and posting it to Community). */
export function mixMenu(id: string, name: string, at: At): void {
	ui.openChoices({ ...at, label: `Options for ${name}`, choices: [...pinChoices({ kind: 'mix', id }), ...postChoice({ kind: 'mix', id })] });
}

/** Deletes a folder; its playlists stay, out of any folder. Said with a way back: the folder again, with them in it. */
export function deleteFolder(f: PlaylistFolder): void {
	const inside = L.playlists.filter((p) => p.folder === f.id).map((p) => p.id);
	const undo = async () => {
		const id = await library.createFolder(f.name);
		for (const p of inside) await library.moveToFolder(p, id);
		if (f.collapsed) await library.foldFolder(id, true);
	};
	void library.deleteFolder(f.id).then(
		() => ui.toast(inside.length ? `Deleted ${f.name}. Its playlists stay` : `Deleted ${f.name}`, { label: 'Undo', run: () => void undo().catch(() => {}) }),
		() => {}
	);
}

/** A folder's menu: open it, rename it, delete it. */
export function folderMenu(f: PlaylistFolder, at: At): void {
	ui.openChoices({
		...at,
		label: `Options for ${f.name}`,
		choices: [
			{ icon: 'folder_open', label: 'Open', run: () => void goto(folderHref(f.id)) },
			{ icon: 'edit', label: 'Rename', ask: { value: f.name, placeholder: 'Folder name', submit: 'Save', make: (name) => void library.renameFolder(f.id, name) } },
			{ icon: 'delete', label: 'Delete folder', danger: true, run: () => deleteFolder(f) }
		]
	});
}

/** The sidebar's "new" menu: a playlist (opened once made), a smart playlist, a folder, a playlist from another
 * player's file. */
export function newMenu(at: At): void {
	ui.openChoices({
		...at,
		label: 'Make something new',
		choices: [
			{
				icon: 'add',
				label: 'New playlist',
				ask: {
					placeholder: 'Playlist name',
					submit: 'Create',
					make: (name) => void library.createPlaylist(name).then((p) => goto(`/playlist/${p.id}`), () => {})
				}
			},
			{ icon: 'queue_music', label: 'New smart playlist', run: () => (ui.smart = { id: null }) },
			{ icon: 'create_new_folder', label: 'New folder', ask: { placeholder: 'Folder name', submit: 'Create', make: (name) => void library.createFolder(name).catch(() => {}) } },
			{ icon: 'playlist_add', label: 'Import a playlist file', run: () => void importPlaylistFile() }
		]
	});
}
