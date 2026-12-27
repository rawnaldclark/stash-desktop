<!-- Community on Home (redrawn 2026-12-26, the owner's pick): Front row, with the stations on the air and this week's top posts taking turns
     in it, one at a time. See all has the lists. Off by Settings › General (or the menu here), it is not drawn and nothing is asked of the
     share service; never in local-files mode or offline. -->
<script lang="ts">
	import { onMount, untrack } from 'svelte';
	import Icon from '../ui/Icon.svelte';
	import { ui } from '../ui/state.svelte';
	import { SESSIONS_ENABLED } from '../sessions/flag';
	import { directory, session } from '../sessions/session.svelte';
	import { communityHome } from './home.svelte';
	import { communityState } from './live.svelte';
	import { topChart } from './chart';
	import { stripShown } from './visible';
	import InlineJoin from './InlineJoin.svelte';
	import FrontRow from './FrontRow.svelte';
	import { frontRow } from './front-row';
	import NamePrompt from '../sessions/NamePrompt.svelte';
	import { stripCards } from '../sessions/strip';
	import { composer } from './posting.svelte';
	import { atEvent } from '../desktop/playlist-folders';

	let now = $state(Date.now());
	const shown = $derived(communityHome.shown);
	const strip = $derived(stripShown({ enabled: SESSIONS_ENABLED, on: directory.on, offline: directory.offline }));
	const items = $derived(
		frontRow(communityState.feed ? topChart(communityState.feed, now).posts : [], strip ? stripCards(directory.following, directory.live) : [], session.role === 'host' ? (session.station?.id ?? null) : null)
	);
	/** Something to show: the posts or the sessions have answered (nothing flashes in before that). */
	const ready = $derived(communityState.feed !== null || (strip && directory.live !== null));

	onMount(() => {
		void communityHome.load();
		// Back to the window: who is on the air may have changed.
		const back = () => {
			if (document.visibilityState !== 'visible' || !shown) return;
			now = Date.now();
			if (SESSIONS_ENABLED) void directory.load({ ifStale: true });
		};
		document.addEventListener('visibilitychange', back);
		return () => document.removeEventListener('visibilitychange', back);
	});
	$effect(() => {
		void communityState.revision; // a post made or taken down
		if (!shown) return;
		untrack(() => {
			now = Date.now();
			void communityState.load({ ifStale: true });
			if (SESSIONS_ENABLED) void directory.load({ ifStale: true });
		});
	});

	function menu(e: MouseEvent) {
		ui.openChoices({
			...atEvent(e),
			label: 'Options for Community',
			choices: [
				{
					icon: 'close',
					label: 'Turn off on Home',
					run: () => {
						void communityHome.set(false);
						ui.toast('Community is off on Home', { label: 'Undo', run: () => void communityHome.set(true) });
					}
				}
			]
		});
	}
</script>

{#snippet heading()}
	<h2 class="vh2">
		Community
		<span class="vh2-r">
			<button type="button" class="vh2-more" aria-haspopup="dialog" onclick={() => composer.pick()}>Post</button>
			<a class="vh2-more" href="/community">See all</a>
			<button type="button" class="act-ib cm-menu" aria-label="Options for Community" aria-haspopup="menu" title="Options" onclick={menu}><Icon name="more_horiz" /></button>
		</span>
	</h2>
	<InlineJoin />
	<NamePrompt />
{/snippet}

{#if shown && ready}
	<section class="hsec cm-home" aria-label="Community">
		{#if items.length}
			<FrontRow {items} {now} header={heading} />
		{:else}
			{@render heading()}
			{#if communityState.feed}
				<p class="s-hint cm-none"><b>Nothing posted this week yet.</b> Share a song or playlist you love. <button type="button" class="lnk" aria-haspopup="dialog" onclick={() => composer.pick()}>Be the first</button></p>
			{/if}
		{/if}
	</section>
{/if}

<style>
	.cm-home { margin-top: 32px; }
	.cm-none b { color: var(--wp-text); font-weight: 600; }
	.vh2-r { display: flex; align-items: center; gap: 10px; }
	.cm-menu { width: 32px; height: 32px; margin: -6px -4px -6px 0; }
</style>
