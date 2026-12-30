<!-- /community/{id}: one post's page, laid out as a playlist's. Its frozen songs play from here (Play, Shuffle, a row); 30 s of them wake
     the vote. Songs the library has play from the library, the rest are found through the add-ons (lib/community/live.svelte.ts). -->
<script lang="ts">
	import { onMount, untrack } from 'svelte';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { player } from '../../../lib/app';
	import { artUrl } from '../../../lib/core';
	import { ageOf, ageText, postFacts, postHeadline } from '../../../lib/community/chart';
	import { communityHome } from '../../../lib/community/home.svelte';
	import InlineJoin from '../../../lib/community/InlineJoin.svelte';
	import { communityState, itemsOf, playPost } from '../../../lib/community/live.svelte';
	import PostCover from '../../../lib/community/PostCover.svelte';
	import VoteControl from '../../../lib/community/VoteControl.svelte';
	import type { Post } from '../../../lib/community/rules';
	import type { LibraryItem } from '../../../lib/api';
	import Icon from '../../../lib/ui/Icon.svelte';
	import TrackRow from '../../../lib/ui/TrackRow.svelte';
	import WindowRows from '../../../lib/ui/WindowRows.svelte';
	import { Settle } from '../../../lib/ui/settle.svelte';
	import { ui } from '../../../lib/ui/state.svelte';
	import '../../../lib/community/community.css';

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

	/** The songs as rows show them: covers through the core's picture path. Playing uses the post's own list (itemsOf). */
	const rows = $derived<LibraryItem[]>(open?.status === 'ok' ? itemsOf(open.post).map((i) => ({ ...i, artwork: i.artwork?.map((a) => ({ ...a, url: artUrl(a.url) ?? a.url })) })) : []);

	const play = (p: Post, at = 0) => void playPost(p, at);
	function shuffle(p: Post) {
		player.setShuffle(true);
		void playPost(p, Math.floor(Math.random() * Math.max(1, rows.length)));
	}
	const queue = (p: Post) => {
		player.enqueue(itemsOf(p), { next: true });
		ui.toast(`Added ${p.title} to Up next`);
	};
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
		<div class="alb-top">
			<div class="alb-cover"><PostCover {post} min={400} /></div>
			<div class="alb-txt">
				<p class="caps">{post.kind === 'song' ? 'Song' : post.kind === 'mix' ? 'Mix' : 'Playlist'} on Community</p>
				<h1 class="alb-title">{post.title}</h1>
				<p class="alb-meta"><b>{headline}</b><span class="sep">{' · '}</span>{post.mine ? 'You' : (post.name || 'Someone')}<span class="sep">{' · '}</span>{ageText(ageOf(post.createdAt, now), true)}</p>
			</div>
		</div>
		{#if open?.status === 'ok'}
			{@const p = open.post}
			<div class="alb-act">
				<button type="button" class="act-play" aria-label="Play {p.title}" onclick={() => play(p)}><Icon name="play_arrow" /></button>
				<button type="button" class="act-ib" aria-label="Shuffle {p.title}" title="Shuffle" onclick={() => shuffle(p)}><Icon name="shuffle" /></button>
				<button type="button" class="act-ib" aria-label="Add {p.title} to Up next" title="Add to Up next" onclick={() => queue(p)}><Icon name="queue_play_next" /></button>
				<span class="cm-vote"><VoteControl post={p} big /></span>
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
			<p class="s-hint cm-note">{p.mine ? 'Your post: it can’t be voted on.' : p.heard ? 'Thanks for listening: your vote counts.' : 'Play it for 30 seconds, then vote.'}</p>
			<div class="trk-list">
				<WindowRows items={rows} key={(it, i) => it.key + i}>
					{#snippet row(it, i)}
						<TrackRow item={it} num={i + 1} album onplay={() => play(p, i)} />
					{/snippet}
				</WindowRows>
			</div>
		{:else}
			<p class="s-hint" aria-busy="true">Loading the songs…</p>
		{/if}
	{/if}
</div>

<style>
	.cm-back { display: inline-flex; align-items: center; gap: 2px; height: 30px; margin: 0 0 14px -6px; padding: 0 12px 0 4px; border-radius: 999px; color: var(--wp-text-2); font: 600 13px/1 var(--font-body); }
	.cm-back :global(.ic) { width: 20px; height: 20px; }
	@media (hover: hover) and (pointer: fine) { .cm-back:hover { color: var(--wp-text); background: var(--wp-hover); } }
	.cm-vote { margin-left: 4px; }
	.cm-td { flex: 1 0 100%; margin-top: -4px; color: var(--wp-text-2); font: 400 13px/1.4 var(--font-body); }
	.cm-note { margin: 0 0 8px; }
</style>
