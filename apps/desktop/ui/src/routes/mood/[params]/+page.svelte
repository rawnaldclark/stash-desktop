<!-- What a tile of the Search page's moods and genres opens: YouTube Music's own rows for it, in its order. A mood's are playlists; a
     genre's are songs, playlists and albums. A playlist opens on the page every playlist of YouTube Music's opens on. -->
<script lang="ts">
	import { page } from '$app/state';
	import { said, type TubeMood } from '../../../lib/core';
	import { MT } from '../../../lib/desktop/moods.svelte';
	import TubeShelves from '../../../lib/desktop/TubeShelves.svelte';
	import { ui } from '../../../lib/ui/state.svelte';

	const params = $derived(page.params.params ?? '');
	let mood = $state.raw<TubeMood | null>(null);
	let trouble = $state<string | null>(null);
	let seq = 0;

	function load() {
		const mine = ++seq;
		mood = null;
		trouble = null;
		MT.page(params).then(
			(m) => mine === seq && (mood = m),
			(e) => mine === seq && (trouble = said(e))
		);
	}
	$effect(() => {
		params;
		if (!ui.offline) load();
	});
	const title = $derived(mood?.title ?? page.url.searchParams.get('name') ?? '');
	const sentence = (t: string) => (/[.!?]$/.test(t) ? t : `${t}.`);
</script>

<div class="view view-in">
	{#if title}<div class="pg-head"><h1 class="pg-title">{title}</h1></div>{/if}
	{#if mood?.shelves.length}
		<TubeShelves shelves={mood.shelves} />
	{:else if ui.offline}
		<p class="s-hint" role="status">Stash is offline: moods and genres come from YouTube Music.</p>
	{:else if trouble}
		<p class="s-hint" role="alert">This page didn’t load. {sentence(trouble)} <button type="button" class="lnk" onclick={load}>Try again</button></p>
	{:else if mood}
		<p class="s-hint" role="status">Nothing to play here right now.</p>
	{:else}
		<p class="s-hint" role="status">Loading…</p>
	{/if}
</div>
