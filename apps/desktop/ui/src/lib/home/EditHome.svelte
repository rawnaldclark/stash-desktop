<!-- The end of either Home: the way into Home layout (HomeLayout.svelte), and a word when every section is hidden. -->
<script lang="ts">
	import Icon from '../ui/Icon.svelte';
	import { ui } from '../ui/state.svelte';

	let { blank }: { /** Every section is hidden. */ blank: boolean } = $props();
</script>

{#if blank}<p class="hm-none">Everything on Home is hidden.</p>{/if}
<p class="hm-edit"><button type="button" class="btn ghost" aria-haspopup="dialog" onclick={() => (ui.layout = true)}><Icon name="tune" /> Edit Home</button></p>

<style>
	.hm-none { margin: 0; padding: 48px 0 0; text-align: center; font: 500 18px/1.4 var(--font-display); color: var(--wp-text-2); }
	.hm-edit { display: grid; justify-items: center; margin: 40px 0 0; }
</style>
