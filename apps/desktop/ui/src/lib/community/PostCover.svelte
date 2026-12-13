<!-- A post's picture, drawn as a playlist's tile is: four covers make a 2x2 mosaic, fewer show the first, none a calm placeholder coloured from the title.
     Covers come from the service's cover hosts and go through the core's picture path (`artUrl`), never straight from the window. -->
<script lang="ts">
	import type { Artwork } from '../api';
	import { artUrl } from '../core';
	import Cover from '../ui/Cover.svelte';
	import { coverUrls } from './chart';
	import type { PostSummary } from './rules';

	let { post, min = 240 }: { post: Pick<PostSummary, 'kind' | 'art' | 'covers' | 'title'>; min?: number } = $props();

	const art = $derived(
		coverUrls(post)
			.map((u) => artUrl(u))
			.filter((u): u is string => !!u)
			.map((url): Artwork[] => [{ url }])
	);
</script>

<span class="tile" aria-hidden="true">
	{#if art.length >= 4}
		<span class="mos">{#each art.slice(0, 4) as a, n (n)}<Cover artwork={a} seed={post.title} min={60} />{/each}</span>
	{:else if art.length > 0}
		<Cover artwork={art[0]} seed={post.title} {min} />
	{:else}
		<Cover seed={post.title} />
	{/if}
</span>
