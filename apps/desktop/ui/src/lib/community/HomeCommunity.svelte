<!-- Community on Home (layout A, the owner's pick): who is live as one row, then two shelves, Playlists & mixes and Songs, each with its own
     See all. Off by Settings › General (or the menu here), it is not drawn and nothing is asked of the share service; never in
     local-files mode or offline. A song card plays; a playlist card opens its page. -->
<script lang="ts">
	import { onMount, untrack } from 'svelte';
	import { shelf } from '../ui/shelf';
	import Icon from '../ui/Icon.svelte';
	import { ui } from '../ui/state.svelte';
	import { SESSIONS_ENABLED } from '../sessions/flag';
	import { directory } from '../sessions/session.svelte';
	import { communityHome } from './home.svelte';
	import { communityState } from './live.svelte';
	import { homeShelves } from './chart';
	import { stripShown } from './visible';
	import InlineJoin from './InlineJoin.svelte';
	import LiveStrip from './LiveStrip.svelte';
	import PostCard from './PostCard.svelte';
	import ShareCard from './ShareCard.svelte';
	import { composer } from './posting.svelte';
	import { atEvent } from '../desktop/playlist-folders';
	import './community.css';

	let now = $state(Date.now());
	const shown = $derived(communityHome.shown);
	const strip = $derived(stripShown({ enabled: SESSIONS_ENABLED, on: directory.on, offline: directory.offline }));
	const shelves = $derived(communityState.feed ? homeShelves(communityState.feed, now) : null);
	/** Something to show: the posts or the sessions have answered (nothing flashes in before that). */
	const ready = $derived(communityState.feed !== null || (strip && directory.live !== null));
	const anything = $derived(!!shelves && (shelves.lists.length > 0 || shelves.songs.length > 0));

	onMount(() => {
		void communityHome.load();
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

{#if shown && ready}
	<section class="hsec cm-home" aria-label="Community">
		<h2 class="vh2">
			Community
			<span class="vh2-r">
				<button type="button" class="vh2-more" aria-haspopup="dialog" onclick={() => composer.pick()}>Post</button>
				<a class="vh2-more" href="/community">See all</a>
				<button type="button" class="act-ib cm-menu" aria-label="Options for Community" aria-haspopup="menu" title="Options" onclick={menu}><Icon name="more_horiz" /></button>
			</span>
		</h2>
		<InlineJoin />
		{#if strip}<LiveStrip />{/if}
		{#if shelves?.lists.length}
			<p class="cm-cap">Playlists &amp; mixes<a class="cm-cap-r" href="/community?kind=lists">See all</a></p>
			<div class="shelf-w" use:shelf>
				<div class="shelf">
					{#each shelves.lists as p (p.id)}<PostCard post={p} {now} />{/each}
					{#if !shelves.songs.length}<ShareCard />{/if}
				</div>
			</div>
		{/if}
		{#if shelves?.songs.length}
			<p class="cm-cap">Songs<a class="cm-cap-r" href="/community?kind=songs">See all</a></p>
			<div class="shelf-w" use:shelf>
				<div class="shelf">
					{#each shelves.songs as p (p.id)}<PostCard post={p} {now} />{/each}
					<ShareCard />
				</div>
			</div>
		{/if}
		{#if shelves && !anything}
			<p class="s-hint cm-none"><b>Nothing posted this week yet.</b> Share a song or playlist you love. <button type="button" class="lnk" aria-haspopup="dialog" onclick={() => composer.pick()}>Be the first</button></p>
		{/if}
	</section>
{/if}

<style>
	.cm-home { margin-top: 32px; }
	.cm-none b { color: var(--wp-text); font-weight: 600; }
	.vh2-r { display: flex; align-items: center; gap: 10px; }
	.cm-menu { width: 32px; height: 32px; margin: -6px -4px -6px 0; }
</style>
