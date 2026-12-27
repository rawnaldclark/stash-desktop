<!-- /community: one Community page (redrawn 2026-12-26): Front row, then the lists behind their chips: Everything (this week, then Earlier), New,
     Live (the old Sessions tab: live now, upcoming, Go live), Playlists, Songs and Yours. Links from before still land: ?tab=new|mine|sessions,
     ?kind=lists|songs. Switched off, it says so and offers to turn it on; a session in progress stays reachable (the player bar's badge
     lands on Live, even then). -->
<script lang="ts">
	import { onMount, untrack } from 'svelte';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { chartPosts, listUi, topChart } from '../../lib/community/chart';
	import FrontRow from '../../lib/community/FrontRow.svelte';
	import { frontRow } from '../../lib/community/front-row';
	import { communityHome } from '../../lib/community/home.svelte';
	import InlineJoin from '../../lib/community/InlineJoin.svelte';
	import { communityState } from '../../lib/community/live.svelte';
	import PostRow from '../../lib/community/PostRow.svelte';
	import type { PostSummary } from '../../lib/community/rules';
	import { composer } from '../../lib/community/posting.svelte';
	import Icon from '../../lib/ui/Icon.svelte';
	import { SESSIONS_ENABLED } from '../../lib/sessions/flag';
	import SessionsPage from '../../lib/sessions/SessionsPage.svelte';
	import { directory, session } from '../../lib/sessions/session.svelte';
	import { stripCards } from '../../lib/sessions/strip';
	import { stripShown } from '../../lib/community/visible';
	import { ui } from '../../lib/ui/state.svelte';

	type Tab = 'top' | 'new' | 'mine' | 'sessions';
	const tabOf = (v: string | null): Tab => (v === 'new' || v === 'mine' || (v === 'sessions' && SESSIONS_ENABLED) ? v : 'top');
	type Kind = 'all' | 'lists' | 'songs';
	/** The page's chips: each a tab or a kind of the old address, so links and the badge keep landing where they did. */
	const CHIPS = [
		['Everything', 'top', 'all'],
		['New', 'new', 'all'],
		['Live', 'sessions', 'all'],
		['Playlists', 'top', 'lists'],
		['Songs', 'top', 'songs'],
		['Yours', 'mine', 'all']
	] as const satisfies readonly (readonly [string, Tab, Kind])[];

	const tab = $derived(tabOf(page.url.searchParams.get('tab')));
	const kind = $derived<Kind>(tab !== 'top' && tab !== 'new' ? 'all' : page.url.searchParams.get('kind') === 'lists' ? 'lists' : page.url.searchParams.get('kind') === 'songs' ? 'songs' : 'all');
	const off = $derived(communityHome.off);
	/** Switched off, Live alone still opens: a running session's badge leads here. */
	const sessionsOnly = $derived(off === 'switched-off' && tab === 'sessions');
	const chips = $derived(CHIPS.filter(([, t]) => (t === 'sessions' ? SESSIONS_ENABLED : !sessionsOnly)));

	let now = $state(Date.now());
	const list = $derived(
		tab === 'mine'
			? // Before Join there is none (and nothing is asked).
				listUi({ source: 'mine', posts: communityState.joined === false ? [] : communityState.mine, failed: communityState.mineFailed }, 'mine', now)
			: listUi({ source: 'feed', posts: communityState.feed, failed: communityState.feedFailed }, tab === 'new' ? 'new' : 'top', now)
	);
	const ofKind = (posts: PostSummary[]) => posts.filter((p) => (kind === 'all' ? true : kind === 'songs' ? p.kind === 'song' : p.kind !== 'song'));

	/** Front row above the lists: what shows at once, one station and three posts. */
	const strip = $derived(stripShown({ enabled: SESSIONS_ENABLED, on: directory.on, offline: directory.offline }));
	const items = $derived(
		frontRow(communityState.feed ? topChart(communityState.feed, now).posts : [], strip ? stripCards(directory.following, directory.live) : [], session.role === 'host' ? (session.station?.id ?? null) : null, 3, 1)
	);
	/** The posts Front row holds already: Everything leaves them out. */
	const inFront = $derived(new Set(items.flatMap((f) => (f.kind === 'post' ? [f.post.id] : []))));

	function go(t: Tab, k: Kind) {
		const q = new URLSearchParams();
		if (t !== 'top') q.set('tab', t);
		if (k !== 'all') q.set('kind', k);
		void goto(`/community${q.size ? `?${q}` : ''}`, { replace: true, reset: false });
	}

	onMount(() => {
		void communityHome.load();
	});
	// The feed: when this page shows posts, and again when posts changed under it (a post made or taken down).
	$effect(() => {
		void communityState.revision;
		const mine = tab === 'mine';
		if (off !== null) return;
		untrack(() => {
			now = Date.now();
			void communityState.load({ ifStale: true }); // Front row, on every list
			if (mine) void communityState.loadMine();
			if (SESSIONS_ENABLED) void directory.load({ ifStale: true });
		});
	});
	const refresh = () => {
		now = Date.now();
		void (tab === 'mine' ? communityState.loadMine() : communityState.load());
	};
	const noun = $derived(kind === 'songs' ? 'songs' : kind === 'lists' ? 'playlists or mixes' : 'posts');
</script>

<svelte:head><title>Community · Stash</title></svelte:head>

{#snippet rows(posts: PostSummary[])}
	<div class="cm-rows">
		{#each posts as p (p.id)}<PostRow post={p} {now} own={tab === 'mine'} />{/each}
	</div>
{/snippet}

{#snippet nothing(line: string, body: string, action: string)}
	<section class="empty cm-empty" aria-label={line}>
		<p class="empty-line">{line}</p>
		<p class="s-hint cm-off-sub">{body}</p>
		<button type="button" class="btn" aria-haspopup="dialog" onclick={() => composer.pick()}>{action}</button>
	</section>
{/snippet}

{#snippet heading()}
	<div class="pg-head">
		<h1 class="pg-title">Community</h1>
		{#if off === null}<button type="button" class="btn" aria-haspopup="dialog" onclick={() => composer.pick()}><Icon name="add" />Post</button>{/if}
	</div>
{/snippet}

<div class="view view-in view-community">
	{#if off === null && items.length}<FrontRow {items} {now} header={heading} />{:else}{@render heading()}{/if}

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
		<div class="cm-bar" role="group" aria-label="Show">
			{#each chips as [label, t, k] (label)}
				{@const on = tab === t && kind === k}
				<button type="button" class="chip" class:on aria-pressed={on} onclick={() => go(t, k)}>{label}</button>
			{/each}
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
				{@render rows(list.rows.map((r) => r.post))}
			{:else if tab === 'new'}
				{@const posts = ofKind(list.rows.map((r) => r.post))}
				{#if posts.length}{@render rows(posts)}{:else}<p class="s-hint">No {noun} yet.</p>{/if}
			{:else}
				{@const chart = ofKind(chartPosts(list))}
				{@const top = kind === 'all' ? chart.filter((p) => !inFront.has(p.id)) : chart}
				{@const earlier = ofKind(list.earlier)}
				{#if !chart.length && !earlier.length}
					<p class="s-hint">No {noun} yet.</p>
				{:else}
					{#if top.length}
						<h2 class="vh2">{list.thisWeek ? 'This week' : 'Top'}</h2>
						{@render rows(top)}
					{/if}
					{#if earlier.length}
						<h2 class="vh2">Earlier</h2>
						{@render rows(earlier)}
					{/if}
				{/if}
			{/if}
		{/if}
	{/if}
</div>

<style>
	.cm-bar { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin: 8px 0 20px; }
	.cm-rows { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 420px), 1fr)); gap: 2px 24px; margin: 0 -12px; }
	.cm-off-sub { margin: 0; text-align: center; }
	.cm-empty { gap: 12px; padding-top: 48px; }
	.cm-off-note { margin: 0 0 8px; }
	.view-community :global(.vh2:not(:first-child)) { margin-top: 28px; }
</style>
