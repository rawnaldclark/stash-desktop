<script lang="ts">
	import { untrack } from 'svelte';
	import { shelf } from '../lib/ui/shelf';
	import { playable, player } from '../lib/app';
	import type { LibraryItem, NewRelease } from '../lib/api';
	import { artUrl } from '../lib/core';
	import { albumHref, albumLink } from '../lib/identity';
	import HomePins from '../lib/home/HomePins.svelte';
	import HomeCommunity from '../lib/community/HomeCommunity.svelte';
	import { communityHome } from '../lib/community/home.svelte';
	import EditHome from '../lib/home/EditHome.svelte';
	import { homeLayout } from '../lib/home/layout.svelte';
	import type { HomeSection } from '../lib/home/sections';
	import { H, pinMenu } from '../lib/home/pins.svelte';
	import type { AlbumMeta, PinRef } from '../lib/home/pins';
	import { atEvent, mixMenu } from '../lib/desktop/playlist-folders';
	import Card from '../lib/ui/Card.svelte';
	import { L, ui } from '../lib/ui/state.svelte';
	import { T } from '../lib/desktop/youtube.svelte';
	import TubeShelves from '../lib/desktop/TubeShelves.svelte';
	import LocalHome from '../lib/desktop/LocalHome.svelte';
	import { songs } from '../lib/ui/format';
	import { historyShelves } from '../lib/home/recent';
	import { M } from '../lib/desktop/mixes.svelte';
	import { tubeItem } from '../lib/app';

	// Whether Community shows on Home is the core's switch, read here: it decides whether its section is drawn at all.
	void communityHome.load();

	/** Stash's mixes with songs, Home's first shelf unless Home layout moves it (Android's Discover). */
	const mixes = $derived(M.list.filter((m) => m.songs.length).map((m) => ({ ...m, items: m.songs.map(tubeItem) })));

	/** Home's shelves from the listening history (lib/home/recent.ts). */
	const shelves = $derived(historyShelves(L.history, playable));
	/** What was played lately on any of the listener's devices, each song once; a song this computer cannot play is left out. */
	const recent = $derived(shelves.recent);
	/** Nothing in the library at all: no songs, likes, plays or playlists. */
	const empty = $derived((L.counts?.tracks ?? 0) === 0 && L.likes.length === 0 && L.history.length === 0 && L.playlists.every((p) => p.items.length === 0));

	/** Old favourites you haven't played lately, from this computer's own plays only, as before (lib/home/jump.ts). */
	const albums = $derived(shelves.albums);
	/** There are songs, but nothing has been played and no playlist made yet: Home has no shelf to show. */
	const quiet = $derived(!recent.length && !L.playlists.length && !albums.length && !L.releases.length);

	/** Records by the artists the listener follows that came out lately. */
	const releaseArt = (art: string | null) => {
		const url = artUrl(art);
		return url ? [{ url }] : undefined;
	};
	const releaseSub = (r: NewRelease) => [r.kind === 'single' ? 'Single' : 'Album', r.artist].join(' · ');

	/** Home's pin button on a shelf card. */
	const pinOf = (r: PinRef, meta?: AlbumMeta) => ({ on: H.has(r), toggle: () => H.toggle(r, meta) });

	const play = (items: LibraryItem[], i = 0, from?: string) => void player.playItems(items, i, { from });

	// YouTube Music's home page under the library's shelves: the listener's own when they signed in.
	const sections = $derived(homeLayout.shown);
	const tubeOn = $derived(T.on && !ui.offline && sections.includes('youtube')); // hidden: not asked for either
	$effect(() => {
		if (tubeOn) untrack(() => void T.refreshAccount().then(() => T.loadHome()));
	});
	const tube = $derived(tubeOn && T.home?.length ? T.home : null);
</script>

{#snippet section(key: HomeSection)}
	{#if key === 'pins'}
		<HomePins />
	{:else if key === 'mixes'}
		{#if mixes.length && !ui.offline}
			<h2 class="vh2">Made for you</h2>
			<div class="shelf-w" use:shelf>
				<div class="shelf">
					{#each mixes as m (m.id)}
						<Card title={m.title} sub={m.description} items={m.items} href="/mix/{m.id}" pin={pinOf({ kind: 'mix', id: m.id })} oncontext={(e) => { e.preventDefault(); mixMenu(m.id, m.title, atEvent(e)); }} />
					{/each}
				</div>
			</div>
		{/if}
	{:else if key === 'recent'}
		{#if recent.length}
			<h2 class="vh2">Recently played</h2>
			<div class="shelf-w" use:shelf>
				<div class="shelf">
					{#each recent as it, i (it.key)}
						<Card title={it.title} sub={it.artist} artwork={it.artwork} label="Play {it.title} by {it.artist}" song={it} onclick={() => play(recent, i, 'Recently played')} />
					{/each}
				</div>
			</div>
		{/if}
	{:else if key === 'community'}
		<HomeCommunity />
	{:else if key === 'releases'}
		{#if L.releases.length}
			<h2 class="vh2">New releases</h2>
			<div class="shelf-w" use:shelf>
				<div class="shelf">
					{#each L.releases as r (r.source + r.id)}
						{@const ref = { kind: 'album', source: r.source, id: r.id } satisfies PinRef}
						{@const meta = { title: r.title, artist: r.artist, artwork: releaseArt(r.art) }}
						<Card title={r.title} sub={releaseSub(r)} artwork={releaseArt(r.art)} href={albumHref({ sourceId: r.source, id: r.id })} pin={{ on: H.has(ref), toggle: () => H.toggle(ref, meta) }} oncontext={(e) => { e.preventDefault(); pinMenu(ref, r.title, atEvent(e), meta); }} />
					{/each}
				</div>
			</div>
		{/if}
	{:else if key === 'playlists'}
		{#if L.playlists.length}
			<h2 class="vh2">Your playlists <a class="vh2-more" href="/library?tab=playlists">Show all</a></h2>
			<div class="shelf-w" use:shelf>
				<div class="shelf">
					{#each L.playlists.slice(0, 8) as p (p.id)}
						<Card title={p.name} sub={songs(p.items.length)} items={p.items} cover={p.cover} href="/playlist/{p.id}" kept={p.download} pin={pinOf({ kind: 'playlist', id: p.id })} />
					{/each}
				</div>
			</div>
		{/if}
	{:else if key === 'jump'}
		{#if albums.length}
			<h2 class="vh2">Jump back in</h2>
			<div class="shelf-w" use:shelf>
				<div class="shelf">
					{#each albums as g (g[0].album + g[0].artist)}
						{@const link = albumLink(g[0])}
						<Card title={g[0].album ?? ''} sub={g[0].artist} artwork={g[0].artwork} label="Play {g[0].album} by {g[0].artist}" menu={{ item: g[0], extra: { group: g } }} pin={link ? pinOf({ kind: 'album', source: link.sourceId, id: link.id }, { title: g[0].album ?? '', artist: g[0].artist, artwork: g[0].artwork }) : undefined} onclick={() => play(g, 0, g[0].album)} />
					{/each}
				</div>
			</div>
		{/if}
	{:else if tube}
		<TubeShelves shelves={tube} />
	{:else if T.on && !ui.offline && T.homeTrouble}
		<p class="s-hint" role="status">YouTube Music’s home did not load: {T.homeTrouble} <button type="button" class="lnk" onclick={() => void T.loadHome(true)}>Try again</button></p>
	{/if}
{/snippet}

{#if ui.local}
	<LocalHome />
{:else if !L.loaded || (empty && ui.mode === undefined)}
	<!-- Nothing in the library, and how Stash runs isn't known yet: the first page may be what comes (routes/+layout.svelte). -->
	<div class="view"></div>
{:else if empty}
	<section class="empty" aria-label="Get started">
		<p class="empty-line">Add a music folder or import a library to begin.</p>
		<a class="btn" href="/settings#library">Open Settings</a>
	</section>
	{#if tube || L.releases.length || mixes.length || communityHome.shown}<div class="view view-in">{@render some(['mixes', 'releases', 'community', 'youtube'])}</div>{/if}
{:else if quiet}
	<section class="empty" aria-label="Get started">
		<p class="empty-line">Play a song and it shows up here.</p>
		<a class="btn" href="/library?tab=songs">Open your library</a>
	</section>
	{#if tube || mixes.length || communityHome.shown}<div class="view view-in">{@render some(['mixes', 'community', 'youtube'])}</div>{/if}
{:else}
	<!-- Home's sections in this window's order (Home layout: lib/home/layout.svelte.ts), one after another straight in the view -->
	<div class="view view-in">
		{#each sections as key (key)}{@render section(key)}{/each}
		<EditHome blank={sections.every((k) => k === 'community' && communityHome.on === false)} />
	</div>
{/if}

<!-- The sections a Home with little on it has, in the listener's order too. -->
{#snippet some(keys: HomeSection[])}
	{#each sections.filter((k) => keys.includes(k)) as key (key)}{@render section(key)}{/each}
{/snippet}
