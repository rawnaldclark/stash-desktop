<!-- The song menu: Play next, Add to Up next, Add to playlist, Go to artist / album (a song of the library), Like. A real menu (arrow keys, Escape, focus returns).
     For a group (a Home album card, or the songs picked in a list) the queue, playlist and like entries act on every song in it. -->
<script lang="ts">
	import { focusNow } from './focus';
	import { tick } from 'svelte';
	import { goto } from '$app/navigation';
	import { library, notPlayed, notPlayedSongs, player, saveSongs, unsaveSongs } from '../app';
	import { NF } from '../desktop/unfound.svelte';
	import { R } from '../desktop/radio.svelte';
	import { knownParts } from '../desktop/credits.svelte';
	import { LIB_REF, LIBRARY_SOURCE } from '../identity';
	import { P } from './pick.svelte';
	import { said } from '../core';
	import { albumLink, artistHref } from '../identity';
	import Icon from './Icon.svelte';
	import { canPost, composer } from '../community/posting.svelte';
	import type { IconName } from './icons';
	import { goToAlbum, goToArtist } from './jump';
	import { L, S, ui } from './state.svelte';
	import { requestSong } from './request';
	import { canMoveDown, canMoveUp } from './up-next';
	import { H, S as SidePins } from '../home/pins.svelte';
	import type { PinRef } from '../home/pins';

	/** The main entries; the playlists to add to; or, before saved files are deleted, the question. */
	let view = $state<'main' | 'playlists' | 'remove'>('main');
	let el = $state<HTMLElement>();
	let pos = $state({ x: 0, y: 0 });
	let naming = $state(false);
	let name = $state('');

	const m = $derived(ui.menu);
	/** What the queue, playlist and like entries act on: the group's songs, else the one song. */
	const targets = $derived(m ? (m.group?.length ? m.group : [m.item]) : []);
	const isGroup = $derived(!!m?.group?.length);
	/** The group is the songs the listener picked in a list (not an album): no one artist or album to go to. */
	const picked = $derived(isGroup && !!m?.picks);
	/** The artists the song's credit names that have their own page here ("Drake & Future": both), at most four. */
	const artists = $derived(m && !isGroup ? knownParts(m.item.artist).slice(0, 4) : []);
	/** Every picked song is one the listener chose not to play (by itself). */
	const allBlocked = $derived(picked && targets.every((t) => L.blockedOf(t) === 'song'));
	/** An album's group (a Home album card): its pin, when its songs know their album page. */
	const albumPin = $derived.by((): PinRef | null => {
		const link = m && isGroup && !picked ? albumLink(m.item) : null;
		return link ? { kind: 'album', source: link.sourceId, id: link.id } : null;
	});
	const allLiked = $derived(targets.length > 0 && targets.every((t) => L.isLiked(t)));
	/** A song no add-on could find: to Library › Not found, opened on it (back on the list if it was set aside). */
	function findIt(row: string) {
		ui.sheet = false;
		void NF.show(Number(row));
	}
	function likeAll() {
		const like = !allLiked;
		for (const t of targets) if (L.isLiked(t) !== like) void (like ? library.like(t) : library.unlike(t));
	}

	$effect(() => {
		if (!m) return;
		view = m.view ?? 'main';
		naming = false;
		name = '';
		pos = { x: m.x, y: m.y };
		const up = !!m.up;
		tick().then(() => {
			if (!el) return;
			const r = el.getBoundingClientRect();
			const x = Math.max(8, Math.min(pos.x, window.innerWidth - r.width - 8));
			const y = Math.max(8, Math.min(up ? pos.y - r.height : pos.y, window.innerHeight - r.height - 8));
			pos = { x, y };
			el.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
		});
	});

	// The other view (the playlists, or back) can be taller: it stays inside the window.
	$effect(() => {
		void view;
		void naming;
		tick().then(() => {
			if (!el) return;
			const h = el.getBoundingClientRect().height;
			if (pos.y + h > window.innerHeight - 8) pos = { ...pos, y: Math.max(8, window.innerHeight - h - 8) };
		});
	});

	function close(refocus = true) {
		const a = m?.anchor;
		ui.closeMenu();
		if (refocus && a?.isConnected) a.focus();
	}

	/** Go to a page, keeping the song playing; a bottom sheet (Up next under compact Now playing) gets out of the way. */
	function go(href: string) {
		ui.sheet = false;
		void goto(href);
	}

	function run(fn: () => void | Promise<unknown>, msg?: string) {
		void fn();
		if (msg) ui.toast(msg);
		close();
	}
	/** A change the core can refuse: the words of success only once it is done (a refusal is said by the shell, in the core's words). */
	function change(fn: () => Promise<unknown>, msg: string) {
		void fn().then(
			() => ui.toast(msg),
			() => {}
		);
		close();
	}

	function onkey(e: KeyboardEvent) {
		if (e.key === 'Escape') {
			e.preventDefault();
			e.stopPropagation();
			if (view !== 'main') {
				view = 'main';
				tick().then(() => el?.querySelector<HTMLElement>('[role="menuitem"]')?.focus());
			} else close();
			return;
		}
		if (naming) return;
		const items = [...(el?.querySelectorAll<HTMLElement>('[role="menuitem"]') ?? [])];
		const i = items.indexOf(document.activeElement as HTMLElement);
		if (e.key === 'ArrowDown') {
			e.preventDefault();
			items[(i + 1) % items.length]?.focus();
		} else if (e.key === 'ArrowUp') {
			e.preventDefault();
			items[(i - 1 + items.length) % items.length]?.focus();
		} else if (e.key === 'Home') {
			e.preventDefault();
			items[0]?.focus();
		} else if (e.key === 'End') {
			e.preventDefault();
			items[items.length - 1]?.focus();
		} else if (e.key === 'Tab') close(false);
	}

	/** Chooses not to play the song, or its artist's songs; or to play them again. Said with a way back. */
	function dontPlay(kind: 'song' | 'artist', on: boolean) {
		if (!m) return;
		const item = m.item;
		const what = kind === 'artist' ? item.artist : `“${item.title}”`;
		void notPlayed(kind, item, on).then(
			() =>
				on
					? ui.toast(`Stash won’t play ${what} on its own`, { label: 'Undo', run: () => void notPlayed(kind, item, false) })
					: ui.toast(`${what} plays again`),
			(e) => ui.toast(said(e))
		);
		close();
	}

	/** Chooses not to play each picked song (by its words), or to play them again; said with a way back. Songs chosen
	 * not to be played before are left as they were. */
	function dontPlayPicked(on: boolean) {
		const songs = on ? targets.filter((t) => !L.blockedOf(t)) : targets;
		// All of them in one go (the core takes them together, and cleans the queue once).
		void notPlayedSongs(songs, on).then(
			() =>
				on
					? ui.toast(`Stash won’t play ${songs.length === 1 ? 'that song' : `these ${songs.length} songs`} on its own`, {
							label: 'Undo',
							run: () => void notPlayedSongs(songs, false).catch((e) => ui.toast(said(e)))
						})
					: ui.toast(`${songs.length === 1 ? 'That song plays' : `These ${songs.length} songs play`} again`),
			(e) => ui.toast(said(e))
		);
		close();
	}

	/** Takes the picked songs out of the playlist in one go. The core takes them out only while the playlist still has
	 * them at those places: it may have changed since they were picked. */
	function removePicked() {
		if (!m?.playlistId || !m.picks) return;
		const id = m.playlistId;
		const picks = m.picks.map((index, i) => ({ index, item: targets[i] }));
		P.clear();
		void library.removeFromPlaylistAt(id, picks).then(
			(done) => ui.toast(done ? `Removed ${picks.length} songs from this playlist` : 'That playlist changed after the songs were picked. Pick them again.'),
			() => {} // said by the shell (the core's own words)
		);
		close();
	}
	/** Songs picked on Downloads: the saved ones, deleted from this computer once the listener says so. */
	function removeSaved() {
		const saved = m?.downloads?.saved ?? [];
		P.clear();
		change(() => unsaveSongs(saved), `Removed ${saved.length === 1 ? 'a song' : `${saved.length} songs`} from this computer`);
	}

	function createAndAdd() {
		if (!m) return;
		const songs = targets;
		const called = name;
		change(async () => {
			const p = await library.createPlaylist(called);
			await library.addToPlaylist(p.id, songs);
		}, `Added to ${called.trim()}`);
	}
</script>

<!-- a press outside closes it; a mouse's Back and Forward buttons (3 and 4) are for ui/back.ts -->
<svelte:window onpointerdown={(e) => { if (e.button < 3 && m && el && !el.contains(e.target as Node)) close(false); }} onresize={() => m && close(false)} />

{#snippet entry(icon: IconName, label: string, fn: () => void, danger = false)}
	<button type="button" role="menuitem" class="mi" class:mi-danger={danger} onclick={fn}><Icon name={icon} /><span>{label}</span></button>
{/snippet}

{#if m}
	<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
	<div class="menu" role="menu" aria-label={picked ? `Options for ${targets.length} songs` : isGroup ? 'Album options' : 'Song options'} tabindex="-1" bind:this={el} style="left:{pos.x}px;top:{pos.y}px" onkeydown={onkey}>
		{#if view === 'main'}
			{#if S.v.listening}
				<!-- Tuned in to a session: the queue is the DJ's, so a song is asked for instead. -->
				{#if !isGroup && !picked}{@const host = S.v.listening.host}{@render entry('queue_music', `Request from ${host}`, () => run(() => requestSong(m.item)))}{/if}
			{:else}
				{@render entry('queue_play_next', 'Play next', () => run(() => player.enqueue(targets, { next: true }), 'Playing next'))}
				{@render entry('queue_music', 'Add to Up next', () => run(() => player.enqueue(targets), 'Added to Up next'))}
			{/if}
			{@render entry('playlist_add', 'Add to playlist', () => {
				view = 'playlists';
				tick().then(() => el?.querySelector<HTMLElement>('[role="menuitem"]')?.focus());
			})}
			{#if R.ready && !isGroup && !S.v.listening && player.canRadio(m.item)}
				{@const item = m.item}
				{@render entry('sensors', 'Start radio', () => run(() => player.startRadio(item)))}
			{/if}
			{#if picked}
				<!-- Songs picked in a list: no one artist or album. -->
			{:else if artists.length}
				{#each artists as a, i (i)}
					{@render entry('person', `Go to ${a.name}`, () => run(() => go(artistHref({ sourceId: LIBRARY_SOURCE, id: String(a.id) }))))}
				{/each}
			{:else}
				{@const song = m.item}
				{@render entry('person', 'Go to artist', () => run(() => goToArtist(song)))}
			{/if}
			{#if !picked}
				<!-- On every song: one that doesn't know its pages (it came as its words only, or its file has no album tag) has them looked up then (jump.ts). -->
				{@const song = m.item}
				{@render entry('album', 'Go to album', () => run(() => goToAlbum(song)))}
			{/if}
			{#if albumPin}
				{@const pinned = H.has(albumPin)}
				{@const item = m.item}
				{@render entry('push_pin', pinned ? 'Unpin from Home' : 'Pin to Home', () => run(() => H.toggle(albumPin, { title: item.album ?? '', artist: item.artist, artwork: item.artwork })))}
				{@render entry('push_pin', SidePins.has(albumPin) ? 'Unpin from the sidebar' : 'Pin to the sidebar', () => run(() => SidePins.toggle(albumPin, { title: item.album ?? '', artist: item.artist, artwork: item.artwork })))}
			{/if}
			{#if isGroup}
				{@render entry(allLiked ? 'check_circle' : 'add_circle_outline', allLiked ? 'Remove from Likes' : `Like all ${targets.length}`, () => run(likeAll))}
			{:else}
				{@render entry(L.isLiked(m.item) ? 'check_circle' : 'add_circle_outline', L.isLiked(m.item) ? 'Remove from Likes' : 'Like', () => run(() => L.toggleLike(m.item)))}
			{/if}
			{#if !isGroup && canPost()}
				{@const item = m.item}
				{@render entry('groups', 'Post to Community', () => run(() => composer.post({ kind: 'song', item })))}
			{/if}
			{#if m.downloads}
				<!-- Picked on Downloads: each song by its own state. -->
				{@const { saved, waiting } = m.downloads}
				{#if waiting.length}
					{@render entry('close', waiting.length === 1 ? 'Don’t save the one on the way' : `Don’t save the ${waiting.length} on the way`, () => {
						P.clear();
						change(() => unsaveSongs(waiting), 'Taken off Downloads');
					})}
				{/if}
				{#if saved.length}
					{@render entry('delete', `Remove ${saved.length === 1 ? 'the saved one' : `${saved.length} saved songs`} from this computer`, () => {
						view = 'remove';
						tick().then(() => el?.querySelector<HTMLElement>('[role="menuitem"]')?.focus());
					})}
				{/if}
			{:else if m.download === 'saved'}
				{@render entry('delete', 'Remove from this computer', () => {
					if (picked) P.clear();
					change(() => unsaveSongs(targets), 'Removed from this computer');
				})}
			{:else if m.download === 'waiting'}
				{@render entry('close', 'Don’t save', () => {
					if (picked) P.clear();
					change(() => unsaveSongs(targets), 'Taken off Downloads');
				})}
			{:else}
				{@render entry('download', isGroup ? `Download all ${targets.length}` : 'Download', () => {
					void saveSongs(targets).then((said) => ui.toast(said), () => {});
					close();
				})}
			{/if}
			{#if targets.some((t) => t.refs?.[LIB_REF] !== undefined && t.saved)}
				{@render entry('edit', isGroup ? `Edit tags of ${targets.length}…` : 'Edit tags…', () => {
					const songs = targets;
					close();
					void library.songRows(songs).then((ids) => ids.length && (ui.editing = { ids }), () => {});
				})}
			{/if}
			{#if !m.downloads && m.playlistId === undefined && targets.some((t) => t.refs?.[LIB_REF] !== undefined)}
				{@render entry('delete', isGroup ? `Delete ${targets.length} from your library…` : 'Delete from your library…', () => {
					const songs = targets;
					close();
					// The question first: it says what the delete touches (playlists, files) before anything goes.
					void library.songRows(songs).then(
						(ids) => {
							if (ids.length) ui.deleting = { what: { ids }, title: songs.length === 1 ? songs[0].title : '' };
							else ui.toast('Not in your library');
						},
						() => {}
					);
				})}
			{/if}
			{#if picked}
				{#if allBlocked}
					{@render entry('block', 'Play these songs again', () => dontPlayPicked(false))}
				{:else}
					{@render entry('block', `Don’t play these ${targets.length} songs`, () => dontPlayPicked(true))}
				{/if}
				{#if m.playlistId !== undefined}
					{@render entry('delete', `Remove ${targets.length} from this playlist`, removePicked)}
				{/if}
			{/if}
			{#if !isGroup}
				{@const how = L.blockedOf(m.item)}
				{#if how === 'song'}
					{@render entry('block', 'Play this song again', () => dontPlay('song', false))}
				{:else if how === 'artist'}
					{@render entry('block', `Play ${m.item.artist} again`, () => dontPlay('artist', false))}
				{:else}
					{@render entry('block', 'Don’t play this song', () => dontPlay('song', true))}
					{@render entry('block', `Don’t play ${m.item.artist}`, () => dontPlay('artist', true))}
				{/if}
			{/if}
			{#if !isGroup && NF.has(m.item)}
				{@render entry('search', 'Find on your add-ons…', () => run(() => void findIt(m.item.refs[LIB_REF])))}
			{/if}
			{#if m.queueIndex !== undefined}
				{#if canMoveUp(m.queueIndex, m.queuePlaying)}{@render entry('arrow_upward', 'Move up', () => run(() => player.move(m.queueIndex!, m.queueIndex! - 1)))}{/if}
				{#if canMoveDown(m.queueIndex, m.queueLength)}{@render entry('arrow_downward', 'Move down', () => run(() => player.move(m.queueIndex!, m.queueIndex! + 1)))}{/if}
				{@render entry('close', 'Remove from Up next', () => run(() => player.removeAt(m.queueIndex!)))}
			{/if}
			{#if m.playlistId !== undefined && m.playlistIndex !== undefined}
				{#if m.playlistLength !== undefined && m.playlistIndex > 0}{@render entry('arrow_upward', 'Move up', () => run(() => library.moveInPlaylist(m.playlistId!, m.playlistIndex!, m.playlistIndex! - 1)))}{/if}
				{#if m.playlistLength !== undefined && m.playlistIndex < m.playlistLength - 1}{@render entry('arrow_downward', 'Move down', () => run(() => library.moveInPlaylist(m.playlistId!, m.playlistIndex!, m.playlistIndex! + 1)))}{/if}
				{@render entry('delete', 'Remove from this playlist', () => run(() => library.removeFromPlaylist(m.playlistId!, m.playlistIndex!)))}
			{/if}
		{:else if view === 'remove'}
			{@const n = m.downloads?.saved.length ?? 0}
			<p class="mh">Delete {n === 1 ? 'its file' : `their ${n} files`} from this computer?</p>
			{@render entry('delete', n === 1 ? 'Delete the file' : `Delete ${n} files`, removeSaved, true)}
			{@render entry('close', 'Keep them', () => close())}
		{:else}
			<p class="mh">Add to playlist</p>
			{#each L.playlists.filter((x) => !x.followed && !x.rules) as p (p.id)}
				{@render entry('library_music', p.name, () => change(() => library.addToPlaylist(p.id, targets), `Added to ${p.name}`))}
			{/each}
			{#if naming}
				<form class="mnew" onsubmit={(e) => { e.preventDefault(); createAndAdd(); }}>
					<input aria-label="Playlist name" placeholder="Playlist name" bind:value={name} use:focusNow maxlength="80" />
					<button type="submit" disabled={!name.trim()}>Create</button>
				</form>
			{:else}
				{@render entry('add', 'New playlist', () => (naming = true))}
			{/if}
		{/if}
	</div>
{/if}
