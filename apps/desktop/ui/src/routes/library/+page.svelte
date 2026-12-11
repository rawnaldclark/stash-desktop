<script lang="ts">
	import { savePlaylistFile } from '../../lib/desktop/playlist-files';
	import { focusNow } from '../../lib/ui/focus';
	import { onMount, untrack } from 'svelte';
	import { goto } from '$app/navigation';
	import { P, type PickList } from '../../lib/ui/pick.svelte';
	import { page } from '$app/state';
	import { library, player } from '../../lib/app';
	import DownloadSwitch from '../../lib/desktop/DownloadSwitch.svelte';
	import type { HistoryEntry, LibraryItem, Playlist } from '../../lib/api';
	import { artUrl, measuring } from '../../lib/core';
	import * as core from '../../lib/core';
	import { BROWSE, COLLECTIONS, isBrowse, isCollection, keysFor, legacyNotFound } from '../../lib/desktop/library-sections';
	import { folders, lastPart, many } from '../../lib/desktop/folders.svelte';
	import { shelf } from '../../lib/ui/shelf';
	import Albums from '../../lib/desktop/Albums.svelte';
	import Artists from '../../lib/desktop/Artists.svelte';
	import Downloads from '../../lib/desktop/Downloads.svelte';
		import { NF } from '../../lib/desktop/unfound.svelte';
	import Songs from '../../lib/desktop/Songs.svelte';
	import Browse from '../../lib/desktop/Browse.svelte';
	import SongTable from '../../lib/desktop/SongTable.svelte';
	import TubeLibrary from '../../lib/desktop/TubeLibrary.svelte';
	import { T } from '../../lib/desktop/youtube.svelte';
	import { artistHref, fold } from '../../lib/identity';
	import Card from '../../lib/ui/Card.svelte';
	import { atEvent, deleteFolder, folderHref, folderMenu, playlistMenu, playlistsWord } from '../../lib/desktop/playlist-folders';
	import Icon from '../../lib/ui/Icon.svelte';
	import TrackRow from '../../lib/ui/TrackRow.svelte';
	import WindowRows from '../../lib/ui/WindowRows.svelte';
	import { L, LS, ui } from '../../lib/ui/state.svelte';
	import { dayLabel, songs } from '../../lib/ui/format';

	/** The songs tab's list (the table or the list with covers): its Play and Shuffle. */
	let songList = $state<{ playAll(shuffle: boolean): unknown }>();
	const TABS = ['songs', 'likes', 'playlists', 'albums', 'artists', 'genres', 'folders', 'youtube', 'downloads', 'history'] as const;
	type Tab = (typeof TABS)[number];
	const tab = $derived<Tab>(TABS.find((t) => t === page.url.searchParams.get('tab')) ?? 'songs');

	// The chips are the ways to look through the whole library; a collection (likes, history, downloads, songs not found,
	// YouTube Music) is a page of its own, opened from the sidebar, and its title says which.
	const browsing = $derived(isBrowse(tab));
	const title = $derived(isCollection(tab) ? COLLECTIONS[tab] : 'Your library');
	$effect(() => {
		void NF.refresh();
	});
	// An old address for the Not found tab opens Downloads on that section.
	$effect(() => {
		const to = legacyNotFound(page.url.search);
		if (to) void goto(to, { replaceState: true });
	});
	onMount(() => {
		void T.refreshAccount();
		void folders.init();
	});

	// Files on this computer missing an album, year, track number or genre: said under the chips, with the way to fill them in.
	let blanks = $state(0);
	$effect(() => {
		void L.changed;
		if (!browsing || measuring) return;
		let gone = false;
		core.fillNow().then(
			(f) => {
				if (!gone) blanks = f.running ? 0 : f.blanks;
			},
			() => {}
		);
		return () => {
			gone = true;
		};
	});

	// Sort orders, remembered in this window per tab.
	const LIKE_SORTS = { recent: 'Recently added', title: 'Title A–Z', artist: 'Artist A–Z', plays: 'Most played', duration: 'Duration' } as const;
	const PL_SORTS = { created: 'Oldest first', recent: 'Recently added', name: 'Name A–Z', updated: 'Recently changed' } as const;
	type LikeSort = keyof typeof LIKE_SORTS;
	type PlSort = keyof typeof PL_SORTS;
	const pick = <T extends string>(v: string | null, all: Record<T, string>, d: T): T => (v && v in all ? (v as T) : d);
	let likeSort = $state<LikeSort>(pick(LS.get('stash.sort.likes'), LIKE_SORTS, 'recent'));
	let plSort = $state<PlSort>(pick(LS.get('stash.sort.playlists'), PL_SORTS, 'created'));
	$effect(() => LS.set('stash.sort.likes', likeSort));
	$effect(() => LS.set('stash.sort.playlists', plSort));

	let q = $state('');
	const needle = $derived(fold(q));
	const hit = (i: LibraryItem) => !needle || fold(`${i.title} ${i.artist} ${i.album ?? ''}`).includes(needle);
	const byText = (a: string, b: string) => a.localeCompare(b, undefined, { sensitivity: 'base', numeric: true });

	const plays = $derived.by(() => {
		const m = new Map<string, number>();
		// This computer's plays: another device's never count here (they are only shown in History).
		for (const h of L.history) if (!h.origin) m.set(h.item.key, (m.get(h.item.key) ?? 0) + 1);
		return m;
	});
	const likes = $derived.by(() => {
		// On the listener's own files only, a like whose song is not on this computer is not listed.
		const l = L.likes.filter((i) => hit(i) && (!ui.local || i.here !== false));
		if (likeSort === 'title') return [...l].sort((a, b) => byText(a.title, b.title));
		if (likeSort === 'artist') return [...l].sort((a, b) => byText(a.artist, b.artist) || byText(a.title, b.title));
		if (likeSort === 'duration') return [...l].sort((a, b) => (b.durationMs ?? 0) - (a.durationMs ?? 0));
		if (likeSort === 'plays') return [...l].sort((a, b) => (plays.get(b.key) ?? 0) - (plays.get(a.key) ?? 0));
		return l;
	});
	const playlists = $derived.by(() => {
		const l = L.playlists.filter((p: Playlist) => !needle || fold(p.name).includes(needle) || p.items.some(hit));
		if (plSort === 'name') return [...l].sort((a, b) => byText(a.name, b.name));
		if (plSort === 'recent') return [...l].sort((a, b) => b.createdAt - a.createdAt);
		if (plSort === 'updated') return [...l].sort((a, b) => b.updatedAt - a.updatedAt);
		return l;
	});
	const historyAll = $derived(L.history.filter((h) => hit(h.item)));
	// History can hold hundreds of plays: show them a page at a time.
	const HIST_PAGE = 300;
	let histShown = $state(HIST_PAGE);
	const history = $derived(historyAll.slice(0, histShown));

	let naming = $state(false);
	let name = $state('');
	/** The folder opened in Library › Playlists (`?folder=`), while it is there. */
	const openFolder = $derived(tab === 'playlists' ? L.folders.find((f) => String(f.id) === page.url.searchParams.get('folder')) : undefined);
	const folderIds = $derived(new Set(L.folders.map((f) => f.id)));
	/** What the grid shows: every match while searching; else the open folder's playlists, or the ones in none. */
	const shownPlaylists = $derived(needle ? playlists : playlists.filter((p) => (openFolder ? p.folder === openFolder.id : !p.folder || !folderIds.has(p.folder))));
	const inFolder = (id: number) => L.playlists.filter((p) => p.folder === id).length;
	let namingFolder = $state(false);
	let folderName = $state('');
	let renamingFolder = $state(false);
	let folderDraft = $state('');
	// Another folder opened (the page stays): what was being named or renamed is let go, so it is not saved onto it. Its
	// id, not the folder: the folders are read again after any change (a like), and that is the same folder.
	const openFolderId = $derived(openFolder?.id);
	$effect(() => {
		void openFolderId;
		untrack(() => {
			renamingFolder = false;
			namingFolder = false;
		});
	});
	async function createFolder() {
		try {
			await library.createFolder(folderName);
			namingFolder = false;
			folderName = '';
		} catch {
			/* said by the shell (the core's own words) */
		}
	}
	async function renameFolder() {
		if (openFolder && folderDraft.trim()) await library.renameFolder(openFolder.id, folderDraft);
		renamingFolder = false;
	}

	const groups = $derived.by(() => {
		const out: { day: string; entries: HistoryEntry[] }[] = [];
		for (const h of history) {
			const day = dayLabel(h.playedAt);
			const last = out[out.length - 1];
			if (last?.day === day) last.entries.push(h);
			else out.push({ day, entries: [h] });
		}
		return out;
	});
	const historyItems = $derived(history.map((h) => h.item));

	/** Songs can be picked in the liked songs and in History; when a list changes, so do the places, and its picks go. */
	const likesPick: PickList = { scope: 'liked', count: () => likes.length, between: (a, b) => likes.slice(a, b + 1), from: 'Your likes' };
	const historyPick: PickList = { scope: 'history', count: () => historyItems.length, between: (a, b) => historyItems.slice(a, b + 1), from: 'History' };
	$effect(() => {
		void likes;
		untrack(() => P.forget('liked'));
	});
	$effect(() => {
		void historyItems;
		untrack(() => P.forget('history'));
	});

	const play = (items: LibraryItem[], i = 0, from = 'Your likes') => void player.playItems(items, i, { from });
	async function create() {
		// Made in the folder open, if one is.
		const into = openFolder?.id;
		try {
			const p = await library.createPlaylist(name);
			if (into !== undefined) await library.moveToFolder(p.id, into);
			naming = false;
			name = '';
			await goto(`/playlist/${p.id}`);
		} catch {
			/* said by the shell (the core's own words) */
		}
	}
	/** Library › Songs lists only the songs on this computer. It follows offline (on while Stash is offline, as the phone's
	 * Download mode hides what is not downloaded), and the chip changes it in between. */
	/** Songs as a table with columns to sort by (a library manager's view), or as the list with covers. */
	let songsTable = $state(LS.get('stash.songs.view') !== 'list');
	$effect(() => LS.set('stash.songs.view', songsTable ? 'table' : 'list'));
	let songsHere = $state(ui.offline);
	$effect(() => {
		songsHere = ui.offline;
	});
	let hereTotal = $state<number | null>(null);
	/** The tabs that are searched from here: Songs asks the core; Liked, Playlists and History filter what is listed. */
	const findable = $derived(
		tab === 'songs' || tab === 'albums' || tab === 'artists' || tab === 'genres' || tab === 'folders' ? (L.counts?.tracks ?? 0) > 0 : tab === 'likes' ? L.likes.length > 0 : tab === 'playlists' || tab === 'downloads' ? true : tab === 'history' ? L.history.length > 0 : false
	);
	/** What the box looks through, said in it. */
	const findWord = $derived(({ songs: 'Search your songs', likes: 'Search your likes', playlists: 'Search your playlists', albums: 'Search your albums', artists: 'Search your artists', genres: 'Search your genres', folders: 'Search your folders', downloads: 'Search your downloads', history: 'Search your history' } as Record<string, string>)[tab] ?? 'Search your library');
</script>

<div class="view view-in view-library">
	<div class="pg-head">
		<h1 class="pg-title">{title}</h1>
		{#if browsing && !measuring}
			<!-- The library's own tools, where the library is: add a folder of music, read the folders again. -->
			<div class="pg-tools">
				{#if folders.scan}
					<span class="pg-status" role="status">Scanning {folders.scan.folder ? lastPart(folders.scan.folder) : 'your music folders'}… {many(folders.scan.report?.files ?? 0, 'file', 'files')}</span>
				{:else}
					{#if folders.notice}<span class="pg-status" class:bad={folders.notice.trouble} role="status">{folders.notice.text}</span>{/if}
					{#if folders.list.length}<button type="button" class="btn ghost" title="Read your music folders again: new songs come in, changed tags are read again" onclick={() => void folders.again()}><Icon name="refresh" />Scan again</button>{/if}
					<button type="button" class="btn ghost" onclick={() => void folders.add()}><Icon name="create_new_folder" />Add a music folder…</button>
				{/if}
			</div>
		{/if}
	</div>
	{#if browsing}
		<nav class="lib-chips" aria-label="Library sections">
			{#each BROWSE as b (b.id)}
				<a class="chip" class:on={tab === b.id} href="/library?tab={b.id}" title="{b.label} ({keysFor(b.id)})" aria-current={tab === b.id ? 'page' : undefined}>{b.label}</a>
			{/each}
		</nav>
		{#if blanks > 0 && tab !== 'playlists' && !measuring}
			<p class="s-hint lib-blanks">{many(blanks, 'file', 'files')} on this computer {blanks === 1 ? 'is' : 'are'} missing an album, year, track number or genre. <button type="button" class="lnk" onclick={() => (ui.filling = true)}>Fill in missing tags…</button></p>
		{/if}
	{/if}

	{#if findable && !measuring}
		<div class="lib-tools">
			<label class="lib-find"><Icon name="search" /><input type="search" placeholder={findWord} aria-label={findWord} bind:value={q} maxlength="100" /></label>
			{#if tab === 'likes'}
				<div class="lib-sort" role="group" aria-label="Sort your likes">{#each Object.entries(LIKE_SORTS) as [k, v] (k)}<button type="button" class="chip" class:on={likeSort === k} aria-pressed={likeSort === k} onclick={() => (likeSort = k as LikeSort)}>{v}</button>{/each}</div>
			{:else if tab === 'playlists'}
				<div class="lib-sort" role="group" aria-label="Sort your playlists">{#each Object.entries(PL_SORTS) as [k, v] (k)}<button type="button" class="chip" class:on={plSort === k} aria-pressed={plSort === k} onclick={() => (plSort = k as PlSort)}>{v}</button>{/each}</div>
			{:else if tab === 'songs' && L.counts}
				<div class="lib-sort" role="group" aria-label="Show"><button type="button" class="chip" class:on={songsTable} aria-pressed={songsTable} title="Columns you can sort by: genre, year, format and more" onclick={() => (songsTable = true)}>Table</button><button type="button" class="chip" class:on={!songsTable} aria-pressed={!songsTable} title="The list with covers" onclick={() => (songsTable = false)}>List</button><button type="button" class="chip" class:on={songsHere} aria-pressed={songsHere} title="Only the songs that play with no connection" onclick={() => (songsHere = !songsHere)}><Icon name="download" />On this computer</button></div>
				{#if !songsTable}<span class="lib-count">{songsHere && hereTotal !== null ? `${hereTotal.toLocaleString()} of ` : ''}{L.counts.tracks.toLocaleString()} {L.counts.tracks === 1 ? 'song' : 'songs'}</span>{/if}
			{/if}
		</div>
	{/if}

	{#if tab === 'songs'}
		<!-- While the window measures itself, the header's search box filters this list in place. -->
		{#if !measuring && (L.counts?.tracks ?? 0) > 0}
			<div class="lib-actions">
				<button type="button" class="act-play" aria-label="Play your library" onclick={() => void songList?.playAll(false)}><Icon name="play_arrow" /></button>
				<button type="button" class="act-ib" aria-label="Shuffle your library" title="Shuffle" onclick={() => void songList?.playAll(true)}><Icon name="shuffle" /></button>
			</div>
		{/if}
		{#if songsTable && !measuring}
			<SongTable query={q} here={songsHere} bind:this={songList} />
		{:else}
			<Songs query={measuring ? ui.q : q} here={songsHere && !measuring} bind:hereTotal bind:this={songList} />
		{/if}
	{:else if tab === 'likes'}
		{#if L.likes.length}
			<div class="lib-actions">
				<button type="button" class="act-play" aria-label="Play your likes" disabled={!likes.length} onclick={() => void player.playAll(likes, { from: 'Your likes' })}><Icon name="play_arrow" /></button>
				<button type="button" class="act-ib" aria-label="Shuffle your likes" title="Shuffle" disabled={!likes.length} onclick={() => void player.shuffleAll(likes, { from: 'Your likes' })}><Icon name="shuffle" /></button>
				<DownloadSwitch list="liked" name="Liked songs" count={L.likes.length} />
				<button type="button" class="act-ib" aria-label="Save your likes as a playlist file" title="Save as a playlist file (.m3u8)" onclick={() => void savePlaylistFile(null)}><Icon name="ios_share" /></button>
				<span class="lib-count">{needle ? `${likes.length} of ${songs(L.likes.length)}` : songs(L.likes.length)}</span>
			</div>
			<div class="trk-list">
				<!-- Thousands of likes: only the rows on screen are built. -->
				<WindowRows items={likes} key={(it) => it.refs.lib ?? it.key}>
					{#snippet row(it, i)}
						<TrackRow item={it} num={i + 1} album pick={likesPick} at={i} onplay={() => play(likes, i)} />
					{/snippet}
				</WindowRows>
			</div>
			{#if !likes.length}<p class="s-hint">Nothing in your likes matches “{q.trim()}”.</p>{/if}
		{:else if L.loaded}
			<p class="s-hint">Songs you like land here. Press the heart on any song.</p>
		{/if}
	{:else if tab === 'playlists'}
		{#if openFolder && !needle}
			<div class="fold-head">
				<a class="act-ib" href="/library?tab=playlists" aria-label="All playlists" title="All playlists"><Icon name="chevron_left" /></a>
				<span class="tile fold-tile"><Icon name="folder_open" /></span>
				{#if renamingFolder}
					<form class="rename" onsubmit={(e) => { e.preventDefault(); void renameFolder(); }}>
						<input aria-label="Folder name" bind:value={folderDraft} maxlength="80" use:focusNow onkeydown={(e) => e.key === 'Escape' && (renamingFolder = false)} />
						<button type="submit" class="btn">Save</button>
					</form>
				{:else}
					<h2 class="fold-name">{openFolder.name}</h2>
				{/if}
				<button type="button" class="act-ib" aria-label="Rename folder" title="Rename" onclick={() => { folderDraft = openFolder.name; renamingFolder = true; }}><Icon name="edit" /></button>
				<button type="button" class="act-ib" aria-label="Delete folder" title="Delete folder (its playlists stay)" onclick={() => { const f = openFolder; void goto('/library?tab=playlists').then(() => deleteFolder(f)); }}><Icon name="delete" /></button>
			</div>
		{/if}
		<div class="cards">
			{#if !needle}
				<button type="button" class="card card-new" onclick={() => { naming = true; namingFolder = false; }} aria-label="New playlist"><span class="tile new-tile"><Icon name="add" /></span><b>New playlist</b></button>
				{#if !openFolder}
					<button type="button" class="card card-new" onclick={() => (ui.smart = { id: null })} aria-label="New smart playlist"><span class="tile new-tile"><Icon name="queue_music" /></span><b>New smart playlist</b></button>
					<button type="button" class="card card-new" onclick={() => { namingFolder = true; naming = false; }} aria-label="New folder"><span class="tile new-tile"><Icon name="create_new_folder" /></span><b>New folder</b></button>
					{#each L.folders as f (f.id)}
						<a class="card" href={folderHref(f.id)} aria-label="{f.name}, folder" oncontextmenu={(e) => { e.preventDefault(); folderMenu(f, atEvent(e)); }}><span class="tile fold-tile"><Icon name="folder" /></span><b>{f.name}</b><i>Folder · {playlistsWord(inFolder(f.id))}</i></a>
					{/each}
				{/if}
			{/if}
			{#each shownPlaylists as p (p.id)}
				<Card title={p.name} sub={p.rules ? `Smart · ${songs(p.items.length)}` : p.followsTube ? `YouTube Music · ${songs(p.items.length)}` : p.followed ? `Mix · ${songs(p.items.length)}` : songs(p.items.length)} items={p.items} cover={p.cover} href="/playlist/{p.id}" kept={p.download} oncontext={(e) => { e.preventDefault(); playlistMenu(p, atEvent(e), true); }} />
			{/each}
		</div>
		{#if needle && !playlists.length}<p class="s-hint">No playlist matches “{q.trim()}”.</p>{/if}
		{#if openFolder && !needle && !shownPlaylists.length}<p class="s-hint">This folder is empty. Drag a playlist onto it in the sidebar, or choose Move to folder on a playlist’s page.</p>{/if}
		{#if namingFolder}
			<form class="new-form" onsubmit={(e) => { e.preventDefault(); void createFolder(); }}>
				<input aria-label="Folder name" placeholder="Folder name" bind:value={folderName} maxlength="80" use:focusNow />
				<button type="submit" class="btn" disabled={!folderName.trim()}>Create</button>
				<button type="button" class="btn ghost" onclick={() => (namingFolder = false)}>Cancel</button>
			</form>
		{/if}
		{#if naming}
			<form class="new-form" onsubmit={(e) => { e.preventDefault(); void create(); }}>
				<input aria-label="Playlist name" placeholder="Playlist name" bind:value={name} maxlength="80" use:focusNow />
				<button type="submit" class="btn" disabled={!name.trim()}>Create</button>
				<button type="button" class="btn ghost" onclick={() => (naming = false)}>Cancel</button>
			</form>
		{/if}
	{:else if tab === 'albums'}
		{#key L.changed}<Albums {q} here={ui.local} />{/key}
	{:else if tab === 'artists'}
		{#if L.followed.length}
			<h2 class="vh2">Following</h2>
			<div class="shelf-w" use:shelf>
				<div class="shelf shelf-artists">
					{#each L.followed as a (a.source + a.id)}
						{@const url = artUrl(a.art)}
						<Card title={a.name} artwork={url ? [{ url }] : undefined} href={artistHref({ sourceId: a.source, id: a.id })} ini={a.name.slice(0, 2).toUpperCase()} />
					{/each}
				</div>
			</div>
			<h2 class="vh2">In your library</h2>
		{/if}
		{#key L.changed}<Artists {q} here={ui.local} />{/key}
	{:else if tab === 'genres'}
		<Browse by="genre" {q} here={ui.local} />
	{:else if tab === 'folders'}
		<Browse by="folder" {q} />
	{:else if tab === 'youtube'}
		<TubeLibrary />
	{:else if tab === 'downloads'}
		<Downloads {q} />
	{:else if groups.length}
		{#each groups as g (g.day)}
			<p class="caps hist-day">{g.day}</p>
			<div class="trk-list">
				{#each g.entries as h, i (h.playedAt + h.item.key + i)}
					<TrackRow item={h.item} album on={h.origin} pick={historyPick} at={historyItems.indexOf(h.item)} onplay={() => play(historyItems, historyItems.indexOf(h.item), 'History')} />
				{/each}
			</div>
		{/each}
		{#if historyAll.length > history.length}
			<button type="button" class="btn ghost hist-more" onclick={() => (histShown += HIST_PAGE)}>Show more</button>
		{/if}
	{:else if L.history.length}
		<p class="s-hint">Nothing you played matches “{q.trim()}”.</p>
	{:else if L.loaded}
		<p class="s-hint">Nothing played yet. What you listen to shows up here.</p>
	{/if}
</div>

<style>
	.lib-tools { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; margin: 0 0 14px; }
	.lib-blanks { margin: -4px 0 14px; max-width: none; }
	.hist-more { margin: 16px 8px 0 0; }
	.lib-find { display: flex; align-items: center; gap: 8px; flex: 1 1 220px; max-width: 360px; height: 38px; padding: 0 12px; border-radius: 10px; background: var(--wp-field); border: 1px solid var(--wp-line); color: var(--wp-text-2); }
	.lib-find:focus-within { outline: 2px solid var(--focus); outline-offset: 2px; }
	.lib-find :global(.ic) { width: 18px; height: 18px; flex: none; }
	.lib-find input { flex: 1; min-width: 0; height: 100%; border: 0; background: none; color: var(--wp-text); font: 400 14px/1 var(--font-body); outline: none; }
	.lib-sort { display: flex; flex-wrap: wrap; gap: 6px; }
</style>
