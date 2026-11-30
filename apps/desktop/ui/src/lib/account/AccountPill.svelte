<!--
	The header's account pill (design D15; the web player's AccountPill.svelte): signed out, a quiet "Sign in" that opens the
	whole-window sign-in; signed in, a ring of four of the listener's covers and "Your Stash", which opens Settings › Your Stash.
	It never shows the Stash name: that is private, for signing in only. Under 1100 px the header drops its labels and the
	ring stands alone.
-->
<script lang="ts">
	import Cover from '../ui/Cover.svelte';
	import Icon from '../ui/Icon.svelte';
	import { L, ui } from '../ui/state.svelte';
	import { listenerCovers, tiles } from './covers';

	const four = $derived(tiles(listenerCovers({ likes: L.likes, history: L.history, playlists: L.playlists }, 4), 4));
</script>

{#if ui.accounts}
	{#if ui.account?.signedIn}
		<a class="hd-dev ap in" href="/settings?c=stash" aria-label="Your Stash" title="Your Stash">
			<span class="ap-ring" aria-hidden="true">{#each four as t, i (i)}<Cover artwork={t.artwork} seed={t.seed} min={64} class="ap-c" eager />{/each}</span>
			<span class="hd-dt">Your Stash</span>
		</a>
	{:else}
		<button type="button" class="hd-dev ap" onclick={() => (ui.accountFlow = 'start')}><Icon name="person" /><span>Sign in</span></button>
	{/if}
{/if}

<style>
	.ap.in { height: 36px; padding: 0 14px 0 4px; border-color: color-mix(in srgb, var(--wp-text) 28%, transparent); background: var(--wp-hover); }
	.ap-ring { flex: none; width: 28px; height: 28px; border-radius: 50%; overflow: hidden; display: grid; grid-template-columns: 1fr 1fr; grid-template-rows: 1fr 1fr; box-shadow: 0 0 0 1.5px color-mix(in srgb, var(--wp-text) 90%, transparent); }
	.ap-ring :global(.ap-c) { display: block; width: 100%; height: 100%; min-width: 0; min-height: 0; object-fit: cover; }
	/* Under 1100 px the header hides its labels: the ring alone. */
	@container wp (max-width: 1099.98px) { .ap.in { padding: 0 4px; } }
</style>
