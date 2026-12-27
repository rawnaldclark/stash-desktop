<script lang="ts">
	import { savePlaylistFile } from '../../../lib/desktop/playlist-files';
	import { focusNow } from '../../../lib/ui/focus';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { library, player } from '../../../lib/app';
	import DownloadSwitch from '../../../lib/desktop/DownloadSwitch.svelte';
	import type { LibraryItem } from '../../../lib/api';
	import Icon from '../../../lib/ui/Icon.svelte';
	import Tile from '../../../lib/ui/Tile.svelte';
	import TrackRow from '../../../lib/ui/TrackRow.svelte';
	import WindowRows from '../../../lib/ui/WindowRows.svelte';
	import { canPost, composer } from '../../../lib/community/posting.svelte';
	import { untrack } from 'svelte';
	import { P, type PickList } from '../../../lib/ui/pick.svelte';
	import { reorder } from '../../../lib/ui/reorder';
	import { playlistKey, playlistOrder } from '../../../lib/desktop/playlist-order';
	import { L, LS, ui } from '../../../lib/ui/state.svelte';
	import { Refused, said } from '../../../lib/core';
	import { songs, totalLength } from '../../../lib/ui/format';
	import { describe } from '../../../lib/desktop/smart';
	import { folderHref, playlistMenu, under } from '../../../lib/desktop/playlist-folders';
	import * as acct from '../../../lib/account/account-client';
	import type { Removal } from '../../../lib/account/account-client';
	import { removalLine } from '../../../lib/account/words';

	const pl = $derived(L.playlists.find((p) => p.id === page.params.id));
	/** A followed mix is its owner's (it came in with an imported library): it plays; its songs are not edited here. */
	const followed = $derived(!!pl?.followed);
	/** A YouTube Music playlist it follows: read again when it is opened and was last read over an hour ago (the core
	 *  reads followed lists every six hours as well). */
	const tube = $derived(pl?.followsTube);
	let readAgain = '';
	$effect(() => {
		const [list, checked, plId] = [tube, pl?.followsCheckedAt ?? 0, pl?.id];
		if (!list || !plId || readAgain === plId || Date.now() - checked < 3_600_000) return;
		readAgain = plId;
		void library.followTube(list).catch(() => {});
	});
	/** A smart playlist fills itself by its rules: its songs are not edited by hand. */
	const smart = $derived(pl?.rules);
	/** The folder it is in, if any. */
	const folder = $derived(pl?.folder ? L.folders.find((f) => f.id === pl.folder) : undefined);
	let editing = $state(false);
	let draft = $state('');
	let confirmDelete = $state(false);
	/** What the delete does here, asked when the question opens (in a Stash account's space it goes from every device signed
	 *  in to it, or waits while this computer catches up): null until the core said, or without accounts. */
	let removal = $state<Removal | null>(null);
	async function ask() {
		removal = null;
		confirmDelete = true;
		if (!ui.accounts || !pl) return;
		const asked = pl.id;
		try {
			const r = await acct.removal(asked);
			if (pl?.id === asked && confirmDelete) removal = r;
		} catch {
			/* the core answers the delete itself */
		}
	}
	const removalSaid = $derived(removalLine(removal, followed));

	const sorts = { manual: 'Playlist order', recent: 'Recently added', oldest: 'Oldest first' };
	const listKey = $derived(pl ? playlistKey(pl) : '');
	const sortKey = $derived(listKey ? `stash.sort.playlist.${listKey}` : '');
	let sort = $derived(LS.get(sortKey) ?? 'manual');
	const canSort = $derived(!!pl && !smart && !followed);
	// The songs, not `pl`: any change in the library (a like, a sync) makes `pl` anew, and its songs only when they changed. The
	// sorted list stays the same one until then, and so do the songs picked in it.
	const songsNow = $derived(pl?.items);
	const positions = $derived.by(() => {
		if (!songsNow || !canSort || (sort !== 'recent' && sort !== 'oldest')) return null;
		const order = playlistOrder(listKey, songsNow);
		return sort === 'recent' ? order.reverse() : order;
	});
	const items = $derived(positions && songsNow ? positions.map((i) => songsNow[i]) : songsNow ?? []);
	// Row selection and playback use display positions. Only edits refer to the playlist's saved positions.
	const original = (i: number) => positions?.[i] ?? i;
	function rowMenu(places: number[]) {
		if (!pl || followed || smart) return {};
		return {
			playlistId: pl.id,
			playlistLength: positions ? undefined : items.length,
			picks: places.map(original),
			playlistIndex: places.length === 1 ? original(places[0]) : undefined
		};
	}

	const play = (items: LibraryItem[], i = 0) => void player.playItems(items, i, { from: pl?.name });

	/** Songs picked in the playlist; the listener's own can then be taken out of it together. */
	const pick: PickList = {
		get scope() {
			return `playlist:${pl?.id ?? ''}`;
		},
		count: () => pl?.items.length ?? 0,
		between: (a, b) => items.slice(a, b + 1),
		get from() {
			return pl?.name;
		},
		extra: rowMenu
	};
	// The playlist's songs changed (one added, taken out, moved): the places did too, and the picks go. A rename or the
	// keep switch leaves them.
	$effect(() => {
		void items;
		untrack(() => P.forget(pick.scope));
	});
	async function rename() {
		if (pl && draft.trim()) await library.renamePlaylist(pl.id, draft);
		editing = false;
	}
	/** A cover being made and kept (the picture is cropped and sent to the core). */
	let picking = $state(false);
	/** Gives the playlist the picked picture: centre-cropped to a square, 512 px, quality 85 (what a Stash account carries). */
	async function pickCover(e: Event & { currentTarget: HTMLInputElement }) {
		const file = e.currentTarget.files?.[0];
		e.currentTarget.value = '';
		if (!pl || !file) return;
		picking = true;
		try {
			const { cropCover } = await import('../../../lib/ui/cover-crop');
			await library.setPlaylistCover(pl.id, await cropCover(file));
		} catch (err) {
			ui.toast(err instanceof Refused ? said(err) : 'That file isn’t a picture Stash can use.');
		} finally {
			picking = false;
		}
	}
	async function removeCover() {
		if (!pl) return;
		const { id, name, cover } = pl;
		try {
			// Read first: it goes from every device, so it can be given back for a few seconds.
			const { base64OfUrl } = await import('../../../lib/ui/cover-crop');
			const back = cover ? await base64OfUrl(cover).catch(() => null) : null;
			await library.setPlaylistCover(id, null);
			ui.toast(`Removed the cover of ${name}`, back ? { label: 'Undo', run: () => void library.setPlaylistCover(id, back).catch((err) => ui.toast(said(err))) } : null);
		} catch (err) {
			ui.toast(said(err));
		}
	}
	async function remove() {
		if (!pl || removal?.how === 'notYet') return;
		try {
			await library.deletePlaylist(pl.id);
			await goto('/library?tab=playlists');
		} catch {
			confirmDelete = false; // said by the shell (the core's own words)
		}
	}
</script>

{#if pl}
	<div class="view view-in view-playlist">
		<div class="alb-top">
			{#if followed}
				<div class="alb-cover"><Tile items={pl.items} seed={pl.name} cover={pl.cover} /></div>
			{:else}
				<label class="alb-cover cov-pick" title="Change cover" aria-busy={picking}>
					<Tile items={pl.items} seed={pl.name} cover={pl.cover} />
					<input class="vh" type="file" accept="image/*" aria-label="Change cover of {pl.name}" disabled={picking} onchange={pickCover} />
					<span class="cov-hint" aria-hidden="true"><Icon name="edit" /></span>
				</label>
			{/if}
			<div class="alb-txt">
				<p class="caps">{smart ? 'Smart playlist' : tube ? 'Follows YouTube Music' : followed ? 'Shared mix' : 'Playlist'}{#if folder}<span class="sep">{' · '}</span><a class="pl-folder" href={folderHref(folder.id)}>{folder.name}</a>{/if}</p>
				{#if editing}
					<form class="rename" onsubmit={(e) => { e.preventDefault(); void rename(); }}>
						<input aria-label="Playlist name" bind:value={draft} maxlength="80" use:focusNow onkeydown={(e) => e.key === 'Escape' && (editing = false)} />
						<button type="submit" class="btn">Save</button>
					</form>
				{:else}
					<h1 class="alb-title">{pl.name}</h1>
				{/if}
				<p class="alb-meta"><b>{songs(pl.items.length)}</b>{#if pl.items.length}<span class="sep">{' · '}</span><span>{totalLength(pl.items)}</span>{/if}</p>
				{#if smart}<p class="pl-rules">{describe(smart)}</p>{/if}
				{#if pl.cover && !followed}<p class="alb-meta"><button type="button" class="lnk" onclick={() => void removeCover()}>Remove cover</button></p>{/if}
			</div>
		</div>
		<div class="alb-act">
			<button type="button" class="act-play" aria-label="Play {pl.name}" disabled={!pl.items.length} onclick={() => void player.playAll(items, { from: pl.name })}><Icon name="play_arrow" /></button>
			<button type="button" class="act-ib" aria-label="Shuffle {pl.name}" title="Shuffle" disabled={!pl.items.length} onclick={() => void player.shuffleAll(items, { from: pl.name })}><Icon name="shuffle" /></button>
			<DownloadSwitch list={pl.id} name={pl.name} count={pl.items.length} />
			{#if smart}<button type="button" class="btn ghost" onclick={() => (ui.smart = { id: pl.id })}>Edit rules</button>{/if}
			<button type="button" class="act-ib" aria-label="Move to folder" title={folder ? `In ${folder.name}` : 'Move to folder'} aria-haspopup="menu" onclick={(e) => playlistMenu(pl, under(e.currentTarget))}><Icon name="drive_file_move" /></button>
			<button type="button" class="act-ib" aria-label="Rename playlist" title="Rename" onclick={() => { draft = pl.name; editing = true; }}><Icon name="edit" /></button>
			<button type="button" class="act-ib" aria-label="Save as a playlist file" title="Save as a playlist file (.m3u8)" onclick={() => void savePlaylistFile(pl.id)}><Icon name="ios_share" /></button>
			{#if canPost()}<button type="button" class="act-ib" aria-label="Post {pl.name} to Community" title="Post to Community" aria-haspopup="dialog" onclick={() => void composer.post({ kind: 'playlist', id: pl.id })}><Icon name="groups" /></button>{/if}
			{#if confirmDelete}
				<button type="button" class="btn danger" disabled={removal?.how === 'notYet'} onclick={remove}>Delete this playlist</button>
				<button type="button" class="btn ghost" onclick={() => (confirmDelete = false)}>Keep it</button>
				{#if removalSaid}<span class="del-where" role={removal?.how === 'notYet' ? 'status' : undefined}>{removalSaid}</span>{/if}
			{:else}
				<button type="button" class="act-ib" aria-label="Delete playlist" title="Delete" onclick={ask}><Icon name="delete" /></button>
			{/if}
		</div>
		{#if !followed && !smart && items.length > 1}
			<div class="lib-sort" role="group" aria-label="Sort songs in playlist" title="For existing songs, addition order starts with the first order seen on this computer.">
				{#each Object.entries(sorts) as [key, label] (key)}
					<button type="button" class="chip" class:on={sort === key} aria-pressed={sort === key} onclick={() => { sort = key; LS.set(sortKey, key); }}>{label}</button>
				{/each}
			</div>
		{/if}
		{#if pl.items.length}
			{#if followed || smart}
				<div class="trk-list">
					<WindowRows items={pl.items} key={(it, i) => it.key + i}>
						{#snippet row(it, i)}
							<TrackRow item={it} num={i + 1} album {pick} at={i} onplay={() => play(pl.items, i)} />
						{/snippet}
					</WindowRows>
				</div>
			{:else}
				<div class="trk-list" use:reorder={{ row: '.trk-row', handle: '.rd-h', onmove: (a, b) => void library.moveInPlaylist(pl.id, a, b) }}>
					{#each items as it, i (it.key + i)}
						<TrackRow item={it} num={i + 1} album handle={!positions} {pick} at={i} onplay={() => play(items, i)} extra={rowMenu([i])} />
					{/each}
				</div>
			{/if}
		{:else if smart}
			<p class="s-hint">No song in your library matches these rules yet. It fills itself when one does.</p>
		{:else}
			<p class="s-hint">This playlist is empty. Use the “more” menu on any song and choose Add to playlist.</p>
		{/if}
	</div>
{:else if !L.loaded}
	<div class="view"></div>
{:else}
	<div class="view view-in">
		<p class="s-hint">That playlist isn’t here. <a class="lnk" href="/library?tab=playlists">Back to your playlists</a></p>
	</div>
{/if}

<style>
	.lib-sort { display: flex; flex-wrap: wrap; gap: 6px; margin-bottom: 12px; }
	/* the picture can be changed by choosing it: a pencil shows on hover or focus (and always on touch) */
	.cov-pick { cursor: pointer; }
	.cov-hint { position: absolute; right: 8px; bottom: 8px; display: grid; place-items: center; width: 32px; height: 32px; border-radius: 50%; color: #fff; background: rgb(0 0 0 / .55); opacity: 0; transition: opacity var(--dur-short); }
	.cov-hint :global(.ic) { width: 18px; height: 18px; }
	.cov-pick:hover .cov-hint, .cov-pick:focus-within .cov-hint { opacity: 1; }
	.cov-pick:focus-within { outline: 2px solid var(--focus); outline-offset: 3px; }
	.cov-pick[aria-busy='true'] { opacity: .6; }
	@media (hover: none) { .cov-hint { opacity: 1; } }
	.pl-rules { margin: 6px 0 0; color: var(--wp-text-2); font: 400 13px/1.45 var(--font-body); }
	/* what a delete in a Stash account's space does, said before it is done */
	.del-where { flex: 1 0 100%; margin-top: -4px; color: var(--wp-text-2); font: 400 13px/1.4 var(--font-body); }
</style>
