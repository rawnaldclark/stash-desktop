<!-- YouTube Music's "Moods & moments" and "Genres" on the Search page, before anything is typed: tiles in YouTube's colours, each with two
     covers from its own page. A tile opens that page (routes/mood). -->
<script lang="ts">
	import { onMount } from 'svelte';
	import type { TubeTile } from '../core';
	import Cover from '../ui/Cover.svelte';
	import { moodHref, tint } from './moods';
	import { MT } from './moods.svelte';

	/** The tiles on screen, told once a scroll has settled: only theirs are the covers that are read. */
	const SETTLE_MS = 250;
	const seen = new Set<string>();
	let timer: ReturnType<typeof setTimeout> | undefined;
	let io: IntersectionObserver | undefined;
	const main = () => document.getElementById('main');

	function onscreen(node: HTMLElement, params: string) {
		node.dataset.mood = params;
		io ??=
			typeof IntersectionObserver === 'undefined'
				? undefined
				: new IntersectionObserver(
						(entries) => {
							for (const e of entries) {
								const p = (e.target as HTMLElement).dataset.mood!;
								if (e.isIntersecting) seen.add(p);
								else seen.delete(p);
							}
							clearTimeout(timer);
							timer = setTimeout(() => MT.look([...seen]), SETTLE_MS);
						},
						{ root: main() }
					);
		io?.observe(node);
		return {
			destroy() {
				io?.unobserve(node);
				seen.delete(params);
			}
		};
	}

	onMount(() => {
		// Back from a tile's page: where the listener was among the tiles.
		const el = main();
		if (el && MT.at !== null) el.scrollTop = MT.at;
		MT.at = null;
		void MT.load();
		return () => {
			clearTimeout(timer);
			io?.disconnect();
			MT.look([]);
		};
	});
	const left = () => (MT.at = main()?.scrollTop ?? null);
</script>

{#snippet section(id: string, title: string, tiles: TubeTile[])}
	{#if tiles.length}
		<h2 class="vh2" id="mt-{id}">{title}</h2>
		<ul class="mt-grid" aria-labelledby="mt-{id}">
			{#each tiles as t (t.params)}
				{@const covers = MT.covers[t.params] ?? []}
				<li>
					<a class="mt" href={moodHref(t)} style="--t:{tint(t.color)}" use:onscreen={t.params} onclick={left}>
						{#if covers[1]}<span class="mt-cv mt-back"><Cover artwork={[{ url: covers[1] }]} seed={t.title} /></span>{/if}
						{#if covers[0]}<span class="mt-cv mt-front"><Cover artwork={[{ url: covers[0] }]} seed={t.title} /></span>{/if}
						<b>{t.title}</b>
					</a>
				</li>
			{/each}
		</ul>
	{/if}
{/snippet}

{@render section('moods', 'Moods & moments', MT.tiles.moods)}
{@render section('genres', 'Genres', MT.tiles.genres)}

<style>
	.mt-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(196px, 1fr)); gap: 10px; }
	/* YouTube's colour as a wash from the title's side, thin enough on dark that the lightest one still leaves the title readable */
	.mt { --mt-w: 42%; position: relative; display: flex; align-items: center; height: 76px; padding: 0 74px 0 14px; border-radius: 14px; overflow: clip; color: var(--wp-text);
		background: linear-gradient(135deg, color-mix(in srgb, var(--t) var(--mt-w), var(--wp-field)), color-mix(in srgb, var(--t) 16%, var(--wp-field))); transition: transform 300ms var(--ease-out-expo); }
	@media (prefers-color-scheme: light) { .mt { --mt-w: 55%; } }
	.mt b { position: relative; z-index: 1; font: 600 15px/1.15 var(--font-body); text-wrap: balance; overflow-wrap: anywhere; display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 3; line-clamp: 3; overflow: hidden; }
	.mt-cv { position: absolute; border-radius: 8px; overflow: clip; box-shadow: 0 4px 10px rgb(0 0 0 / .35); transition: transform 300ms var(--ease-out-expo); }
	.mt-cv :global(.cv) { width: 100%; height: 100%; }
	.mt-back { width: 44px; height: 44px; right: 38px; top: 4px; rotate: -24deg; }
	.mt-front { width: 48px; height: 48px; right: 8px; top: 15px; rotate: -6deg; }
	@media (hover: hover) and (pointer: fine) { .mt:hover { transform: scale(1.015); } }
	@media (prefers-reduced-motion: reduce) { .mt, .mt-cv { transition: none; } .mt:hover { transform: none; } }
</style>
