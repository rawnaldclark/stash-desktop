<!-- A cover's own colours behind what stands on it (Front row, a post's page): blurred, held back so the words read over a white cover too, and
     faded out at every edge. The next cover's come up over the last one's, slowly; nothing in it moves. Put it in a box that isolates. -->
<script lang="ts">
	import { untrack } from 'svelte';

	let { url, tint = '#2e1b6e' }: { url: string | undefined; /** without a cover */ tint?: string } = $props();

	type Layer = { n: number; url: string | undefined; tint: string };
	let n = 0;
	let layers = $state<Layer[]>(untrack(() => [{ n: n++, url, tint }]));
	$effect(() => {
		const next = { url, tint };
		untrack(() => {
			const last = layers.at(-1)!;
			if (last.url === next.url && last.tint === next.tint) return;
			const own = { n: n++, ...next };
			layers = matchMedia('(prefers-reduced-motion: reduce)').matches ? [own] : [...layers.slice(-2), own];
		});
	});
	/** The layers whose cover has loaded: until then it's the tint alone. */
	let come = $state<Record<number, boolean>>({});
	/** It is up: only the newest is left. */
	const settled = (l: Layer) => (layers = layers.filter((x) => x.n >= l.n));
</script>

<div class="cg" aria-hidden="true">
	{#each layers as l (l.n)}
		<span class="cg-l" class:in={l.n > 0} style:background-color={l.tint} onanimationend={(e) => e.target === e.currentTarget && settled(l)}>
			{#if l.url}<img src={l.url} alt="" crossorigin="anonymous" decoding="async" class:here={come[l.n]} onload={() => (come[l.n] = true)} />{/if}
		</span>
	{/each}
</div>

<style>
	.cg { position: absolute; inset: -20px -24px -8px; z-index: -1; overflow: hidden; pointer-events: none; -webkit-mask: linear-gradient(transparent, #000 34%, #000 60%, transparent), linear-gradient(90deg, transparent, #000 22%, #000 78%, transparent); -webkit-mask-composite: source-in; mask: linear-gradient(transparent, #000 34%, #000 60%, transparent), linear-gradient(90deg, transparent, #000 22%, #000 78%, transparent); mask-composite: intersect; }
	.cg-l { position: absolute; inset: -12%; filter: blur(46px) saturate(1.3) brightness(.34); }
	img { display: block; width: 100%; height: 100%; object-fit: cover; opacity: 0; transition: opacity 600ms; }
	img.here { opacity: 1; }
	@media (prefers-color-scheme: light) { .cg { opacity: .2; } .cg-l { filter: blur(46px) saturate(1.2); } }
	@media (prefers-reduced-motion: no-preference) { .cg-l.in { animation: cg-come 1.8s ease both; } }
	@keyframes cg-come { from { opacity: 0; } }
</style>
