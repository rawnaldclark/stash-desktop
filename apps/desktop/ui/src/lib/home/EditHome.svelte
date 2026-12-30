<!-- The end of either Home: the way into Home layout (HomeLayoutSheet.svelte), and a word when nothing shows above it: every section is hidden, or
     those that are on have nothing in them. -->
<script lang="ts">
	import Icon from '../ui/Icon.svelte';
	import { ui } from '../ui/state.svelte';

	let { blank }: { /** Every section is hidden. */ blank: boolean } = $props();
</script>

<p class="hm-none" class:now={blank}>{blank ? 'Everything on Home is hidden.' : 'Nothing to show here yet.'}</p>
<p class="hm-edit"><button type="button" class="btn ghost" aria-haspopup="dialog" onclick={() => (ui.layout = true)}><Icon name="tune" /> Edit Home</button></p>

<style>
	.hm-none { margin: 0; padding: 48px 0 0; text-align: center; font: 500 18px/1.4 var(--font-display); color: var(--wp-text-2); }
	/* only when it is the first thing on Home, and (unless everything is hidden) not while what is on may still be coming */
	.hm-none:not(:first-child) { display: none; }
	.hm-none:not(.now) { animation: hm-none 200ms 1.2s backwards; }
	@keyframes hm-none { from { opacity: 0; } }
	.hm-edit { display: grid; justify-items: center; margin: 40px 0 0; }
</style>
