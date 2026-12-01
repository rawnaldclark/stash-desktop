<!-- A group's lead: a small pile of up to three covers, the front one clear and the two behind it dimmer (Namida's
     artwork-first group rows). With no cover to show, a calm placeholder from `seed`. `count` rides on the rail's pile. -->
<script lang="ts">
	import type { LibraryItem } from '../api';
	import Cover from './Cover.svelte';

	let { covers = [], seed = '', count }: { covers?: LibraryItem[]; seed?: string; count?: number } = $props();
	/** Back to front: the front cover is drawn last. */
	const stack = $derived((covers.length ? covers : [undefined]).slice(0, 3).reverse());
</script>

<span class="pile" aria-hidden="true" data-n={stack.length}>
	{#each stack as c, n (n)}
		<span class="pile-c pile-{stack.length - 1 - n}"><Cover artwork={c?.artwork} seed={c?.title ?? seed} min={60} /></span>
	{/each}
	{#if count !== undefined}<span class="pile-n">{count}</span>{/if}
</span>

<style>
	.pile { position: relative; width: 50px; height: 44px; flex: none; display: block; }
	.pile-c { position: absolute; width: 38px; height: 38px; border-radius: 6px; overflow: hidden; box-shadow: 0 2px 6px rgba(0, 0, 0, .6); outline: 1px solid rgba(0, 0, 0, .4); }
	.pile-c :global(.cv) { width: 100%; height: 100%; }
	.pile-0 { left: 0; top: 6px; }
	.pile-1 { left: 6px; top: 3px; filter: brightness(.75); }
	.pile-2 { left: 12px; top: 0; filter: brightness(.55); }
	/* a single cover sits in the middle of the space */
	.pile[data-n='1'] .pile-0 { left: 6px; top: 3px; }
	.pile-n { display: none; position: absolute; right: -2px; bottom: -4px; min-width: 20px; height: 18px; padding: 0 5px; border-radius: 9px; background: var(--wp-field); border: 1px solid var(--wp-side); color: var(--wp-text); font: 600 10.5px/16px var(--font-body); text-align: center; font-variant-numeric: tabular-nums; z-index: 2; }
	/* the rail: a little larger piles, with the count */
	:global(.wp-g.rail) .pile { width: 48px; height: 46px; }
	:global(.wp-g.rail) .pile-c { width: 36px; height: 36px; }
	:global(.wp-g.rail) .pile-0 { top: 8px; }
	:global(.wp-g.rail) .pile-n { display: block; }
	@container wp (max-width: 1099.98px) {
		.pile { width: 48px; height: 46px; }
		.pile-c { width: 36px; height: 36px; }
		.pile-0 { top: 8px; }
		.pile-n { display: block; }
	}
</style>
