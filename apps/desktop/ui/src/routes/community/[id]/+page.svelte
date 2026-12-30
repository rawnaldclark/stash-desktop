<!-- /community/{id}: one post's page, as Front row's inside (2026-12-26): its cover beside who made it and when, the title and what you can do,
     on the cover's own colours; under it the songs, as a playlist's. Its frozen songs play from here (Play, Shuffle, a row); 30 s of them wake
     the vote. Songs the library has play from the library, the rest are found through the add-ons (lib/community/live.svelte.ts). -->
<script lang="ts">
	import { onMount, untrack } from 'svelte';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { library, player } from '../../../lib/app';
	import { artUrl } from '../../../lib/core';
	import { ageOf, ageText, coverUrls, postFacts, postHeadline } from '../../../lib/community/chart';
	import { communityHome } from '../../../lib/community/home.svelte';
	import InlineJoin from '../../../lib/community/InlineJoin.svelte';
	import { communityState, itemsOf, playPost, postPlay } from '../../../lib/community/live.svelte';
	import PostCover from '../../../lib/community/PostCover.svelte';
	import CoverGlow from '../../../lib/community/CoverGlow.svelte';
	import QuietVotes from '../../../lib/community/QuietVotes.svelte';
	import type { Post } from '../../../lib/community/rules';
	import type { LibraryItem } from '../../../lib/api';
	import Icon from '../../../lib/ui/Icon.svelte';
	import LikeButton from '../../../lib/ui/LikeButton.svelte';
	import TrackRow from '../../../lib/ui/TrackRow.svelte';
	import WindowRows from '../../../lib/ui/WindowRows.svelte';
	import { Settle } from '../../../lib/ui/settle.svelte';
	import { L, ui } from '../../../lib/ui/state.svelte';

	const id = $derived(page.params.id ?? '');
	const open = $derived(communityState.post?.id === id ? communityState.post : null);
	const off = $derived(communityHome.off);
	/** What is known of the post: the opened one, else its row in a list while the songs load. */
	const post = $derived(open?.status === 'ok' ? open.post : open?.status === 'loading' ? open.summary : null);
	let now = $state(Date.now());

	onMount(() => void communityHome.load());
	$effect(() => {
		const want = id;
		if (!want || off !== null) return;
		untrack(() => {
			now = Date.now();
			void communityState.open(want);
		});
		return () => communityState.close();
	});

	/** The post's songs, as they were posted. */
	const songs = $derived<LibraryItem[]>(open?.status === 'ok' ? itemsOf(open.post) : []);
	/** The songs as rows show them: covers through the core's picture path. Playing uses the post's own list (itemsOf). */
	const rows = $derived<LibraryItem[]>(songs.map((i) => ({ ...i, artwork: i.artwork?.map((a) => ({ ...a, url: artUrl(a.url) ?? a.url })) })));

	const play = (p: Post, at = 0) => void playPost(p, at);
	const playerState = player.state;
	/** What plays is from this post: its big button pauses it, and goes on. */
	const onIt = $derived(open?.status === 'ok' && postPlay.of($playerState.current?.qid) === open.post.id);
	const playing = $derived(onIt && $playerState.playing);
	function shuffle(p: Post) {
		player.setShuffle(true);
		void playPost(p, Math.floor(Math.random() * Math.max(1, rows.length)));
	}
	const queue = (p: Post) => {
		player.enqueue(itemsOf(p), { next: true });
		ui.toast(`Added ${p.title} to Up next`);
	};
	/** The post's songs as a playlist of your own, with its name. */
	let saving = $state(false);
	async function saveCopy(p: Post) {
		if (saving || !songs.length) return;
		const had = L.playlists.find((l) => l.name.toLowerCase() === p.title.toLowerCase() && songs.every((s) => l.items.some((x) => x.key === s.key)));
		if (had) return void ui.toast(`“${p.title}” is already in your playlists`);
		saving = true;
		try {
			const made = await library.createPlaylist(p.title);
			await library.addToPlaylist(made.id, songs);
			ui.toast(`Saved “${p.title}” to your playlists`);
			await goto(`/playlist/${made.id}`);
		} catch {
			/* said by the shell (the core's own words) */
		} finally {
			saving = false;
		}
	}
	// ---- taking your own post down
	let asking = $state(false);
	let going = $state(false);
	/** "Take down" shows where the bin was pressed: the second click of a double click isn't the answer. */
	const settle = new Settle();
	$effect(() => () => settle.end());
	function ask() {
		asking = true;
		settle.begin();
	}
	$effect(() => {
		void id;
		asking = false;
	});
	async function takeDown(p: Post) {
		if (going) return;
		going = true;
		try {
			if (!(await communityState.takeDown(p.id))) return; // said why
			ui.toast('Post taken down');
			await goto('/community?tab=mine');
		} finally {
			going = false;
			asking = false;
		}
	}
	/** The service counts a post toward the day's three for 24 hours, taken down or not. */
	const countsToday = (p: Post) => now - p.createdAt < 86_400_000;

	const headline = $derived(open?.status === 'ok' ? postHeadline(open.post) : post ? postFacts(post) : '');
</script>

<svelte:head><title>{post ? `${post.title} · Community` : 'Community'} · Stash</title></svelte:head>

<div class="view view-in view-playlist view-post">
	<a class="cm-back" href="/community"><Icon name="chevron_left" />Community</a>
	{#if off === 'local' || off === 'offline' || off === 'switched-off'}
		<p class="s-hint">{off === 'local' ? 'Community is for the streaming app.' : off === 'offline' ? 'Stash is offline: Community needs the internet.' : 'Community is off.'}</p>
	{:else if open?.status === 'gone'}
		<p class="s-hint">This post is no longer available. <a class="lnk" href="/community">Back to Community</a></p>
	{:else if open?.status === 'failed'}
		<p class="s-hint">{open.message} <button type="button" class="lnk" onclick={() => void communityState.open(id)}>Try again</button></p>
	{:else if !post}
		<div aria-busy="true"></div>
	{:else}
		<InlineJoin />
		{@const did = post.kind === 'song' ? 'posted' : 'made'}
		<div class="po-top">
			<CoverGlow url={artUrl(coverUrls(post)[0])} />
			<div class="po-cover"><PostCover {post} min={400} /></div>
			<div class="po-txt">
				<p class="po-k">{post.mine ? 'You' : post.name || 'Someone'} {did} this {ageText(ageOf(post.createdAt, now), true)}</p>
				<h1 class="po-title">{post.title}</h1>
				<p class="po-f">{headline}</p>
				{#if open?.status === 'ok'}
					{@const p = open.post}
					<div class="alb-act po-act">
						<button type="button" class="act-play" aria-label="{playing ? 'Pause' : 'Play'} {p.title}" onclick={() => (onIt ? player.toggle() : play(p))}><Icon name={playing ? 'pause' : 'play_arrow'} /></button>
						{#if p.kind !== 'song'}<button type="button" class="act-ib" aria-label="Shuffle {p.title}" title="Shuffle" onclick={() => shuffle(p)}><Icon name="shuffle" /></button>{/if}
						<button type="button" class="act-ib" aria-label="Add {p.title} to Up next" title="Add to Up next" onclick={() => queue(p)}><Icon name="queue_play_next" /></button>
						{#if p.kind === 'song'}
							<LikeButton item={songs[0]} class="act-ib" />
						{:else}
							<button type="button" class="btn ghost" disabled={saving || !songs.length} aria-busy={saving} onclick={() => void saveCopy(p)}>Save a copy</button>
						{/if}
						<QuietVotes post={p} />
						{#if p.mine}
							{#if asking}
								<button type="button" class="btn danger" disabled={going || !settle.ready} aria-busy={going} aria-describedby="cm-td" onclick={(e) => settle.answers(e) && void takeDown(p)}>Take down</button>
								<button type="button" class="btn ghost" disabled={going} onclick={() => (asking = false)}>Cancel</button>
								<span class="cm-td" id="cm-td" role="status">Take down this post? It leaves Community for everyone.{countsToday(p) ? ' It still counts toward today’s three posts.' : ''}</span>
							{:else}
								<button type="button" class="act-ib" aria-label="Take down my post" title="Take down my post" onclick={ask}><Icon name="delete" /></button>
							{/if}
						{/if}
					</div>
				{:else}
					<p class="s-hint" aria-busy="true">Loading the songs…</p>
				{/if}
			</div>
		</div>
		{#if open?.status === 'ok'}
			{@const p = open.post}
			<div class="trk-list">
				<WindowRows items={rows} key={(it, i) => it.key + i}>
					{#snippet row(it, i)}
						<TrackRow item={it} num={i + 1} album onplay={() => play(p, i)} />
					{/snippet}
				</WindowRows>
			</div>
		{/if}
	{/if}
</div>

<style>
	.cm-back { display: inline-flex; align-items: center; gap: 2px; height: 30px; margin: 0 0 14px -6px; padding: 0 12px 0 4px; border-radius: 999px; color: var(--wp-text-2); font: 600 13px/1 var(--font-body); }
	.cm-back :global(.ic) { width: 20px; height: 20px; }
	@media (hover: hover) and (pointer: fine) { .cm-back:hover { color: var(--wp-text); background: var(--wp-hover); } }
	.cm-td { flex: 1 0 100%; margin-top: -4px; color: var(--wp-text-2); font: 400 13px/1.4 var(--font-body); }
	.po-top { position: relative; isolation: isolate; display: grid; grid-template-columns: minmax(180px, 300px) minmax(0, 1fr); gap: 36px; align-items: end; padding: 4px 0 26px; }
	.po-cover { border-radius: 12px; overflow: clip; box-shadow: 0 18px 44px rgb(0 0 0 / .42); }
	.po-txt { min-width: 0; }
	.po-k { margin: 0; font: 600 14px/1.4 var(--font-body); color: var(--wp-text); }
	.po-title { margin: 6px 0 8px; font: 700 clamp(30px, 4.4vw, 54px)/1.08 var(--font-display); letter-spacing: -.025em; text-wrap: balance; overflow-wrap: anywhere; color: var(--wp-text); }
	.po-f { margin: 0; font: 400 15px/1.45 var(--font-body); color: color-mix(in srgb, var(--wp-text) 80%, transparent); }
	.po-act :global(.qv-n) { color: color-mix(in srgb, var(--wp-text) 80%, transparent); }
	.po-act { margin: 20px 0 0; }
	@media (max-width: 760px) { .po-top { grid-template-columns: 1fr; } .po-cover { max-width: 260px; } }
</style>
