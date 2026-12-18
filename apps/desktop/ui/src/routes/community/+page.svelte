<!-- /community: Community's See all. Top (this week, then Earlier), New, Your posts, and Sessions (the old Sessions tab: live now, upcoming, Go live).
     Kind chips (?kind=lists|songs) narrow Top and New. Switched off, it says so and offers to turn it on; a session in progress stays
     reachable (the player bar's badge lands on the Sessions tab, even then). -->
<script lang="ts">
	import { onMount, untrack } from 'svelte';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { chartPosts, listUi } from '../../lib/community/chart';
	import { communityHome } from '../../lib/community/home.svelte';
	import InlineJoin from '../../lib/community/InlineJoin.svelte';
	import { communityState } from '../../lib/community/live.svelte';
	import PostCard from '../../lib/community/PostCard.svelte';
	import type { PostSummary } from '../../lib/community/rules';
	import { composer } from '../../lib/community/posting.svelte';
	import Icon from '../../lib/ui/Icon.svelte';
	import { SESSIONS_ENABLED } from '../../lib/sessions/flag';
	import SessionsPage from '../../lib/sessions/SessionsPage.svelte';
	import { ui } from '../../lib/ui/state.svelte';
	import '../../lib/community/community.css';

	type Tab = 'top' | 'new' | 'mine' | 'sessions';
	const tabOf = (v: string | null): Tab => (v === 'new' || v === 'mine' || (v === 'sessions' && SESSIONS_ENABLED) ? v : 'top');
	const KINDS = [
		['all', 'All'],
		['lists', 'Playlists & mixes'],
		['songs', 'Songs']
	] as const;
	type Kind = (typeof KINDS)[number][0];

	const tab = $derived(tabOf(page.url.searchParams.get('tab')));
	const kind = $derived<Kind>(page.url.searchParams.get('kind') === 'lists' ? 'lists' : page.url.searchParams.get('kind') === 'songs' ? 'songs' : 'all');
	const off = $derived(communityHome.off);
	/** Switched off, the Sessions tab alone still opens: a running session's badge leads here. */
	const sessionsOnly = $derived(off === 'switched-off' && tab === 'sessions');

	let now = $state(Date.now());
	const list = $derived(
		tab === 'mine'
			? // Before Join there is none (and nothing is asked).
				listUi({ source: 'mine', posts: communityState.joined === false ? [] : communityState.mine, failed: communityState.mineFailed }, 'mine', now)
			: listUi({ source: 'feed', posts: communityState.feed, failed: communityState.feedFailed }, tab === 'new' ? 'new' : 'top', now)
	);
	const ofKind = (posts: PostSummary[]) => posts.filter((p) => (kind === 'all' ? true : kind === 'songs' ? p.kind === 'song' : p.kind !== 'song'));

	function go(next: { tab?: Tab; kind?: Kind }) {
		const q = new URLSearchParams();
		const t = next.tab ?? tab;
		const k = next.kind ?? kind;
		if (t !== 'top') q.set('tab', t);
		if (k !== 'all' && t !== 'sessions' && t !== 'mine') q.set('kind', k);
		void goto(`/community${q.size ? `?${q}` : ''}`, { replaceState: true });
	}

	onMount(() => {
		void communityHome.load();
	});
	// The feed: when this page shows posts, and again when posts changed under it (a post made or taken down).
	$effect(() => {
		void communityState.revision;
		if (off !== null || tab === 'sessions') return;
		untrack(() => {
			now = Date.now();
			void (tab === 'mine' ? communityState.loadMine() : communityState.load({ ifStale: true }));
		});
	});
	const refresh = () => {
		now = Date.now();
		void (tab === 'mine' ? communityState.loadMine() : communityState.load());
	};
	const noun = $derived(kind === 'songs' ? 'songs' : kind === 'lists' ? 'playlists or mixes' : 'posts');
</script>

<svelte:head><title>Community · Stash</title></svelte:head>

{#snippet grid(posts: PostSummary[])}
	<div class="cards">
		{#each posts as p (p.id)}<PostCard post={p} {now} own={tab === 'mine'} />{/each}
	</div>
{/snippet}

{#snippet nothing(line: string, body: string, action: string)}
	<section class="empty cm-empty" aria-label={line}>
		<p class="empty-line">{line}</p>
		<p class="s-hint cm-off-sub">{body}</p>
		<button type="button" class="btn" aria-haspopup="dialog" onclick={() => composer.pick()}>{action}</button>
	</section>
{/snippet}

<div class="view view-in view-community">
	<div class="pg-head">
		<h1 class="pg-title">Community</h1>
		{#if off === null && tab !== 'sessions'}<button type="button" class="btn" aria-haspopup="dialog" onclick={() => composer.pick()}><Icon name="add" />Post</button>{/if}
	</div>

	{#if off === 'local'}
		<p class="s-hint">Community is for the streaming app. Switch Stash to stream in Settings › General to use it.</p>
	{:else if off === 'offline'}
		<p class="s-hint">Stash is offline: Community needs the internet.</p>
	{:else if off === 'unknown'}
		<div aria-busy="true"></div>
	{:else if off === 'switched-off' && !sessionsOnly}
		<section class="empty" aria-label="Community is off">
			<p class="empty-line">Community is off</p>
			<p class="s-hint cm-off-sub">Playlists, mixes and songs other people posted, and who is live, are hidden from Home and here.</p>
			<button type="button" class="btn" onclick={() => void communityHome.set(true)}>Turn on</button>
		</section>
	{:else}
		<div class="cm-bar">
			<div class="seg" role="tablist" aria-label="Community">
				{#if !sessionsOnly}
					<button type="button" role="tab" class="seg-i" aria-selected={tab === 'top'} onclick={() => go({ tab: 'top' })}>Top</button>
					<button type="button" role="tab" class="seg-i" aria-selected={tab === 'new'} onclick={() => go({ tab: 'new' })}>New</button>
					<button type="button" role="tab" class="seg-i" aria-selected={tab === 'mine'} onclick={() => go({ tab: 'mine' })}>Your posts</button>
				{/if}
				{#if SESSIONS_ENABLED}<button type="button" role="tab" class="seg-i" aria-selected={tab === 'sessions'} onclick={() => go({ tab: 'sessions' })}>Sessions</button>{/if}
			</div>
			{#if tab === 'top' || tab === 'new'}
				<div class="cm-kinds" role="group" aria-label="Show">
					{#each KINDS as [id, label] (id)}
						<button type="button" class="chip" class:on={kind === id} aria-pressed={kind === id} onclick={() => go({ kind: id })}>{label}</button>
					{/each}
				</div>
			{/if}
		</div>

		{#if sessionsOnly}
			<p class="s-hint cm-off-note">Community is off on Home. <button type="button" class="lnk" onclick={() => void communityHome.set(true)}>Turn on</button></p>
		{/if}

		{#if tab === 'sessions'}
			<SessionsPage embedded />
		{:else}
			<InlineJoin />
			{#if list.kind === 'loading'}
				<p class="s-hint" aria-busy="true">Loading Community…</p>
			{:else if list.kind === 'failed'}
				<p class="s-hint">Couldn’t reach Community. <button type="button" class="lnk" onclick={refresh}>Try again</button></p>
			{:else if list.kind === 'empty'}
				{#if tab === 'mine'}
					{@render nothing('You have no posts up', 'A post stays up for 90 days.', 'Share something')}
				{:else if tab === 'new'}
					{@render nothing('Nothing new yet', 'Share a song or playlist you love.', 'Be the first')}
				{:else}
					{@render nothing('Nothing posted this week yet', 'Share a song or playlist you love.', 'Be the first')}
				{/if}
			{:else if tab === 'mine'}
				{@render grid(list.rows.map((r) => r.post))}
			{:else if tab === 'new'}
				{@const posts = ofKind(list.rows.map((r) => r.post))}
				{#if posts.length}{@render grid(posts)}{:else}<p class="s-hint">No {noun} yet.</p>{/if}
			{:else}
				{@const top = ofKind(chartPosts(list))}
				{@const earlier = ofKind(list.earlier)}
				{#if !top.length && !earlier.length}
					<p class="s-hint">No {noun} yet.</p>
				{:else}
					{#if top.length}
						<h2 class="vh2">{list.thisWeek ? 'This week' : 'Top'}</h2>
						{@render grid(top)}
					{/if}
					{#if earlier.length}
						<h2 class="vh2">Earlier</h2>
						{@render grid(earlier)}
					{/if}
				{/if}
			{/if}
		{/if}
	{/if}
</div>

<style>
	.cm-bar { display: flex; flex-wrap: wrap; align-items: center; gap: 12px 20px; margin: 0 0 20px; }
	.cm-kinds { display: flex; flex-wrap: wrap; gap: 8px; }
	.cm-off-sub { margin: 0; text-align: center; }
	.cm-empty { gap: 12px; padding-top: 48px; }
	.cm-off-note { margin: 0 0 8px; }
	.view-community :global(.vh2:not(:first-child)) { margin-top: 32px; }
</style>
