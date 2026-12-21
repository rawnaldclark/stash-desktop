/**
 * Posting to Community, wired to the app: the one composer PostDialog.svelte draws, and the "Post to Community" the menus and pages
 * offer. Offered only while Community shows here (the app's `LocalPostToCommunity`): never in local-files mode, offline or switched off.
 */
import { goto } from '$app/navigation';
import { library, tubeItem } from '../app';
import { post } from '../core';
import { M, mixOf } from '../desktop/mixes.svelte';
import { LIB_REF, type LibraryItem } from '../identity';
import type { WireTrack } from '../share/rules';
import { serviceMix } from '../ui/side-library';
import { L, LS, ui, type Choice } from '../ui/state.svelte';
import { PostComposer } from './composer.svelte';
import { communityHome } from './home.svelte';
import { community } from './key';
import { client, communityState } from './live.svelte';
import { NAME_KEY } from './name';
import { listDraft, listProblem, postTrack, songDraft, type Drafted } from './post-draft';

/** What any "Post to Community" asks to post: a song, a playlist (its id), or one of Stash's mixes (its id). */
export type PostTarget = { kind: 'song'; item: LibraryItem } | { kind: 'playlist'; id: string } | { kind: 'mix'; id: string };

/** The songs as a post carries them; what the library says of its own songs is read from the core. */
async function tracksOf(items: LibraryItem[]): Promise<WireTrack[]> {
	const ids = items.map((i) => Number(i.refs?.[LIB_REF])).filter((id) => Number.isSafeInteger(id));
	const rows = new Map<number, unknown>();
	if (ids.length) {
		const { songs } = await post<{ songs: { id: number }[] }>('/api/community/songs', { ids });
		for (const s of songs) rows.set(s.id, s);
	}
	return items.map((i) => postTrack(i, rows.get(Number(i.refs?.[LIB_REF]))));
}

/** A playlist is a "mix" where the sidebar says so too: one a service made for the listener. */
export const playlistKind = (p: { rules?: unknown; external?: string }): 'mix' | 'playlist' => (!p.rules && serviceMix(p.external) ? 'mix' : 'playlist');

async function draft(target: PostTarget): Promise<Drafted> {
	if (target.kind === 'song') return songDraft((await tracksOf([target.item]))[0]!);
	let list: { kind: 'playlist' | 'mix'; name: string; items: LibraryItem[] };
	if (target.kind === 'mix') {
		const mix = M.list.find((m) => m.id === target.id) ?? (await mixOf(target.id));
		list = { kind: 'mix', name: mix.title, items: mix.songs.map(tubeItem) };
	} else {
		const p = L.playlists.find((x) => x.id === target.id);
		list = p ? { kind: playlistKind(p), name: p.name, items: p.items } : { kind: 'playlist', name: '', items: [] };
	}
	const problem = listProblem(list.items.length);
	return problem ? { problem } : listDraft(list.kind, list.name, await tracksOf(list.items));
}

class Composer extends PostComposer<PostTarget> {
	override pick(): void {
		super.pick();
		ui.posting = this.open;
	}
	override post(target: PostTarget, from?: 'pick' | 'menu'): Promise<void> {
		const run = super.post(target, from);
		ui.posting = this.open;
		return run;
	}
	override close(): void {
		super.close();
		ui.posting = this.open;
	}
}

export const composer = new Composer({
	client,
	key: () => community.key(),
	draft,
	name: () => LS.get(NAME_KEY)?.trim() ?? '',
	setName: (name) => {
		if (name === LS.get(NAME_KEY)) return;
		LS.set(NAME_KEY, name);
		// Sessions read it when they loaded: the next room uses the new one.
		void import('../sessions/session.svelte').then((m) => m.session.setName(name)).catch(() => {});
	},
	posted: (id, from) => {
		communityState.posted();
		const href = `/community/${id}`;
		if (from === 'pick') {
			ui.toast('Posted to Community');
			void goto(href);
		} else ui.toast('Posted to Community', { label: 'See it', run: () => void goto(href) });
	}
});

/** Whether "Post to Community" is offered now. */
export const canPost = (): boolean => communityHome.shown;

/** "Post to Community" for a menu of choices; nothing while it isn't offered. */
export const postChoice = (target: PostTarget): Choice[] => (canPost() ? [{ icon: 'groups', label: 'Post to Community', run: () => void composer.post(target) }] : []);
