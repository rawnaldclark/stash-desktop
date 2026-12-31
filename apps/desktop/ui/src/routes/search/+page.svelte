<script lang="ts">
	import { page } from '$app/state';
	import { player, searchApi } from '../../lib/app';
	import type { LibraryItem, SearchResult } from '../../lib/api';
	import { albumHref, artistHref } from '../../lib/identity';
	import Card from '../../lib/ui/Card.svelte';
	import Empty from '../../lib/ui/Empty.svelte';
	import Icon from '../../lib/ui/Icon.svelte';
	import Cover from '../../lib/ui/Cover.svelte';
	import TrackRow from '../../lib/ui/TrackRow.svelte';
	import type { PickList } from '../../lib/ui/pick.svelte';
	import { shelf } from '../../lib/ui/shelf';
	import { openSongMenu, songMenu } from '../../lib/ui/song-menu';
	import { clearRecent, loadRecent, recentId, removeRecent, S, saveRecent, saveRecentSong, L, ui, type RecentEntry } from '../../lib/ui/state.svelte';
	import { requestSong } from '../../lib/ui/request';
	import { goto } from '$app/navigation';
	import LinkPanel from '../../lib/desktop/LinkPanel.svelte';
	import MoodTiles from '../../lib/desktop/MoodTiles.svelte';
	import { MT } from '../../lib/desktop/moods.svelte';
	import { mayOpen, searchUrl } from '../../lib/desktop/link-open';

	const q = $derived((page.url.searchParams.get('q') ?? '').trim());
	let result = $state.raw<SearchResult | null>(null);
	let loading = $state(false);
	let failedAll = $state(false);
	let open = $state<Record<string, boolean>>({});
	let recent = $state(loadRecent());
	/** A pasted link in the box (a web address, or a `spotify:` name) is read as a link, not searched for. */
	const isLink = $derived(/^(https?:\/\/|spotify:)\S+$/i.test(q));
	/** The Links option under an empty box: open, it is a field to paste a link into. */
	let pasting = $state(false);
	let pasted = $state('');
	let pasteBox = $state<HTMLInputElement>();
	const openLink = (text: string) => {
		const link = text.trim();
		if (!link) return;
		pasting = false;
		pasted = '';
		void goto(searchUrl(link, true));
	};
	/** Opens the field, with what is on the clipboard already in it when that is a link (the window may not be allowed to read it). */
	async function startPasting() {
		pasting = true;
		try {
			const clip = (await navigator.clipboard.readText()).trim();
			if (/^(https?:\/\/|spotify:)\S+$/i.test(clip) && !pasted) pasted = clip;
		} catch {
			// No clipboard: the listener pastes it themselves.
		}
		pasteBox?.focus();
		pasteBox?.select();
	}

	// Keep the header box in step with the address (back/forward, a recent search). The address is read first, also while the listener is
	// in the box: an effect that did not read it then would never run again.
	$effect(() => {
		const now = q;
		if (document.activeElement?.id !== 'q') ui.q = now;
	});

	$effect(() => {
		const query = q;
		if (!query || isLink) {
			result = null;
			loading = false;
			failedAll = false;
			recent = loadRecent();
			return;
		}
		// A new query lets the one before it go: its answers (an add-on's can take seconds) are not waited for.
		const stop = new AbortController();
		loading = true;
		searchApi.search(query, { signal: stop.signal, onLibrary: (r) => !stop.signal.aborted && ((result = r), (failedAll = false), (loading = false)) }).then(
			(r) => {
				if (stop.signal.aborted) return;
				result = r;
				failedAll = false;
				loading = false;
				if (r.top.length) saveRecent(query);
			},
			() => {
				if (stop.signal.aborted) return;
				result = null;
				failedAll = true; // the core did not answer
				loading = false;
			}
		);
		return () => stop.abort();
	});

	const topItems = $derived<LibraryItem[]>(result?.top ?? []);
	const sections = $derived(result?.bySource ?? []);
	const pick = $derived(result?.topPick ?? { kind: 'track' as const });
	// The song card is the first song; behind an artist or album card the songs start at the first one.
	const songStart = $derived(pick.kind === 'track' ? 1 : 0);
	const top = $derived(pick.kind === 'track' ? topItems[0] : undefined);
	const topRest = $derived(topItems.slice(songStart, songStart + 5));
	const nothing = $derived(!!result && !result.pending.length && topItems.length === 0 && result.artists.length === 0 && result.albums.length === 0 && result.playlists.length === 0 && sections.every((s) => s.items.length === 0));
	/** Two letters for an artist with no picture ("Vince Staples" -> "VS"). */
	const initials = (name: string) => name.replace(/[([{].*?[)\]}]/g, ' ').split(/\s+/).filter((w) => /\p{L}/u.test(w)).slice(0, 2).map((w) => w.match(/\p{L}/u)![0].toUpperCase()).join('');
	/** The add-ons that gave no results, each with its own words for why. */
	const failed = $derived(result?.failed ?? []);
	const sentence = (t: string) => (/[.!?]$/.test(t) ? t : `${t}.`);
	/** Add-ons are asked too: the hint under an empty search box says so. */
	const withAddons = $derived(L.sources.some((a) => a.enabled && !a.problem && a.resources.includes('search')));

	// A tapped result plays on its own: the rest of the results are not queued behind it.
	const play = (items: LibraryItem[], i: number) => {
		const it = items[i];
		if (!it) return;
		saveRecentSong(it);
		// Tuned in to a session: the DJ plays, so a song found is asked for (as the rows do).
		if (S.v.listening) return requestSong(it);
		void player.playItems([it], 0, { from: 'Search' });
	};
	/** Songs can be picked among the top songs, and among each add-on's. */
	const topPick: PickList = { scope: 'search:top', count: () => topRest.length, between: (a, b) => topRest.slice(a, b + 1), from: 'Search' };
	const sectionPicks = new Map<string, PickList>();
	function sectionPick(sourceId: string): PickList {
		let list = sectionPicks.get(sourceId);
		if (!list) {
			const items = () => sections.find((s) => s.sourceId === sourceId)?.items ?? [];
			list = { scope: `search:${sourceId}`, count: () => items().length, between: (a, b) => items().slice(a, b + 1), from: 'Search' };
			sectionPicks.set(sourceId, list);
		}
		return list;
	}
	const playRecent = (e: Extract<RecentEntry, { kind: 'song' }>) => (S.v.listening ? requestSong(e.item) : void player.playItems([e.item], 0, { from: 'Search' }));
	const forget = (e: RecentEntry) => {
		removeRecent(e);
		recent = loadRecent();
	};
	const clearAll = () => {
		clearRecent();
		recent = [];
	};
	const SHOW = 5;
</script>

<div class="view view-in view-search">
	{#if isLink}
		<LinkPanel text={q} auto={mayOpen(page.url.searchParams)} />
	{:else if !q}
		{#if !ui.offline}
			<div class="lk-opt">
				{#if pasting}
					<form class="lk-form" onsubmit={(e) => { e.preventDefault(); openLink(pasted); }}>
						<span class="rs-pic"><Icon name="link" /></span>
						<input bind:this={pasteBox} bind:value={pasted} class="lk-input" type="url" placeholder="Paste a Spotify, YouTube Music or Tidal link" aria-label="A link to a playlist, an album or a song" onkeydown={(e) => { if (e.key === 'Escape') { pasting = false; pasted = ''; } }} />
						<button type="submit" class="btn" disabled={!pasted.trim()}>Open</button>
					</form>
				{:else}
					<button type="button" class="rs-main lk-open" onclick={startPasting}>
						<span class="rs-pic"><Icon name="link" /></span>
						<span class="rs-txt"><b>Links</b><i>Paste a Spotify or YouTube Music link to add or download a playlist, an album or a song, or a Tidal link to open an album</i></span>
					</button>
				{/if}
			</div>
		{/if}
		{#if recent.length}
			<div class="rs-head">
				<p class="caps">Recent searches</p>
				<button type="button" class="rs-clear" onclick={clearAll}>Clear all</button>
			</div>
			{#if MT.any}
				<!-- One row, so the moods and genres under it are in sight. -->
				<div class="shelf-w" use:shelf>
					<ul class="shelf rs-line">
						{#each recent as r (recentId(r))}
							<li class="rs-chip" use:songMenu={r.kind === 'song' ? { item: r.item } : null}>
								{#if r.kind === 'query'}
									<a class="rs-go" href="/search?q={encodeURIComponent(r.q)}"><span class="rs-dot"><Icon name="history" /></span><b>{r.q}</b></a>
								{:else}
									<button type="button" class="rs-go" aria-label="{S.v.listening ? 'Request' : 'Play'} {r.item.title} by {r.item.artist}" title="{r.item.title} · {r.item.artist}" onclick={() => playRecent(r)}><span class="rs-dot"><Cover artwork={r.item.artwork} seed={r.item.title} class="cv" /></span><b>{r.item.title}</b></button>
								{/if}
								<button type="button" class="rs-off" aria-label="Remove {r.kind === 'query' ? r.q : r.item.title} from recent searches" title="Remove" onclick={() => forget(r)}><Icon name="close" /></button>
							</li>
						{/each}
					</ul>
				</div>
			{:else}
				<ul class="rs-list">
					{#each recent as r (recentId(r))}
						<li class="rs-row" use:songMenu={r.kind === 'song' ? { item: r.item } : null}>
							{#if r.kind === 'query'}
								<a class="rs-main" href="/search?q={encodeURIComponent(r.q)}">
									<span class="rs-pic"><Icon name="history" /></span>
									<span class="rs-txt"><b>{r.q}</b></span>
								</a>
							{:else}
								<button type="button" class="rs-main" onclick={() => playRecent(r)}>
									<span class="rs-pic"><Cover artwork={r.item.artwork} seed={r.item.title} min={100} class="cv" /></span>
									<span class="rs-txt"><b>{r.item.title}</b><i>{r.item.artist}</i></span>
								</button>
							{/if}
							<button type="button" class="rs-x" aria-label="Remove from recent searches" title="Remove" onclick={() => forget(r)}><Icon name="close" /></button>
						</li>
					{/each}
				</ul>
			{/if}
		{:else}
			<p class="s-hint">{ui.offline ? 'Stash is offline: songs, albums and artists from your library.' : withAddons ? 'Songs, albums and artists from your library, and songs from every add-on you have.' : 'Songs, albums and artists from your library.'}</p>
		{/if}
		{#if MT.on}<MoodTiles />{/if}
	{:else if loading && !result}
		<p class="s-hint" role="status">Searching</p>
	{:else if failedAll}
		<Empty line="The Stash core is not answering." />
	{:else if nothing}
		<p class="s-hint" role="status">Nothing found for “{q}”. Try fewer words or another spelling.</p>
		{#each failed as f (f.sourceId)}<p class="s-hint">{f.name} gave no results: {sentence(f.message)}</p>{/each}
	{:else if result}
		{#if ui.offline && withAddons}<p class="s-hint">Stash is offline: only your library is searched.</p>{/if}
		<div class="sr">
			{#if top || pick.kind !== 'track'}
				<div class="sr-top">
					<div class="top-col">
						<h2 class="vh2">Top result</h2>
						{#if pick.kind === 'artist'}
							<div class="top-card">
								<a class="top-main" href={artistHref({ sourceId: pick.artist.sourceId, id: pick.artist.id })}>
									<span class="top-cv"><Cover artwork={pick.artist.artwork} seed={pick.artist.name} min={200} class="cv" ini={initials(pick.artist.name)} /></span>
									<span class="top-kind">Artist</span>
									<b>{pick.artist.name}</b>
								</a>
							</div>
						{:else if pick.kind === 'album'}
							<div class="top-card">
								<a class="top-main" href={albumHref({ sourceId: pick.album.sourceId, id: pick.album.id })}>
									<span class="top-cv"><Cover artwork={pick.album.artwork} seed={pick.album.title} min={200} class="cv" /></span>
									<span class="top-kind">Album</span>
									<b>{pick.album.title}</b>
									<i>{pick.album.artist}</i>
								</a>
							</div>
						{:else if top}
							<div class="top-card" use:songMenu={{ item: top }}>
								<button type="button" class="top-main" onclick={() => play(topItems, 0)} aria-label="{S.v.listening ? 'Request' : 'Play'} {top.title} by {top.artist}">
									<span class="top-cv"><Cover artwork={top.artwork} seed={top.title} min={200} class="cv" /></span>
									<span class="top-kind">Song</span>
									<b>{top.title}</b>
									<i>{top.artist}</i>
								</button>
								<span class="top-play" aria-hidden="true"><Icon name="play_arrow" /></span>
								<button type="button" class="more top-more" aria-label="More for {top.title}" aria-haspopup="menu" onclick={(e) => openSongMenu({ item: top }, e.currentTarget)}><Icon name="more_horiz" /></button>
							</div>
						{/if}
					</div>
					{#if topRest.length}
						<div class="songs-col">
							<h2 class="vh2">Songs</h2>
							<div class="sr-songs">
								{#each topRest as it, i (it.key)}
									<TrackRow item={it} pick={topPick} at={i} onplay={() => play(topItems, i + songStart)} />
								{/each}
							</div>
						</div>
					{/if}
				</div>
			{/if}
			{#if result.artists.length}
				<h2 class="vh2 sec-h">Artists</h2>
				<div class="shelf-w" use:shelf>
					<div class="shelf shelf-artists">
						{#each result.artists as a (a.sourceId + a.id)}
							<Card title={a.name} artwork={a.artwork} href={artistHref({ sourceId: a.sourceId, id: a.id })} ini={initials(a.name)} />
						{/each}
					</div>
				</div>
			{/if}
			{#if result.albums.length}
				<h2 class="vh2 sec-h">Albums</h2>
				<div class="shelf-w" use:shelf>
					<div class="shelf shelf-albums">
						{#each result.albums as al (al.sourceId + al.id)}
							<Card title={al.title} sub={[al.year, al.artist].filter(Boolean).join(' · ')} artwork={al.artwork} href={albumHref({ sourceId: al.sourceId, id: al.id })} />
						{/each}
					</div>
				</div>
			{/if}
			{#if result.playlists.length}
				<h2 class="vh2 sec-h">Playlists</h2>
				<div class="shelf-w" use:shelf>
					<div class="shelf shelf-albums">
						{#each result.playlists as pl (pl.sourceId + pl.id)}
							<Card title={pl.title} sub={pl.author} artwork={pl.artwork} href={albumHref({ sourceId: pl.sourceId, id: pl.id })} />
						{/each}
					</div>
				</div>
			{/if}
			{#each sections as sec (sec.sourceId)}
				{#if sec.items.length}
					<h2 class="vh2 sec-h">{sec.name}</h2>
					<div class="sec-list">
						{#each open[sec.sourceId] ? sec.items : sec.items.slice(0, SHOW) as it, i (it.key + i)}
							<TrackRow item={it} album tag={sec.tags?.[it.refs[sec.sourceId] ?? '']} pick={sectionPick(sec.sourceId)} at={i} onplay={() => play(sec.items, i)} />
						{/each}
					</div>
					{#if sec.items.length > SHOW}
						<button type="button" class="more-btn" onclick={() => (open[sec.sourceId] = !open[sec.sourceId])}>{open[sec.sourceId] ? 'Show fewer' : `Show all ${sec.items.length}`}</button>
					{/if}
				{/if}
			{/each}
			{#if result.pending.length}
				<p class="s-hint" role="status">Asking {result.pending.join(', ')}…</p>
			{/if}
			{#each failed as f (f.sourceId)}<p class="s-hint">{f.name} gave no results: {sentence(f.message)}</p>{/each}
		</div>
	{/if}
</div>

<style>
	.lk-opt { max-width: 640px; margin: 4px 0 12px; }
	.lk-open { width: 100%; }
	@media (hover: hover) and (pointer: fine) { .lk-open:hover { background: var(--wp-hover); } }
	.lk-form { display: flex; align-items: center; gap: 12px; padding: 6px 8px; }
	.lk-input { flex: 1 1 auto; min-width: 0; height: 40px; padding: 0 12px; border-radius: 10px; border: 1px solid var(--wp-line-2); background: transparent; color: var(--wp-text); font: 400 14px/1 var(--font-body); }
	.rs-line { gap: 8px; align-items: center; }
	.rs-chip { flex: none; display: flex; align-items: center; max-width: 260px; height: 36px; border-radius: 999px; background: var(--wp-field); color: var(--wp-text); scroll-snap-align: start; }
	.rs-go { display: flex; align-items: center; gap: 8px; min-width: 0; height: 100%; padding: 0 0 0 4px; border-radius: 999px; }
	.rs-go b { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font: 600 13px/1.3 var(--font-body); }
	.rs-dot { display: grid; place-items: center; flex: none; width: 28px; height: 28px; overflow: clip; border-radius: 50%; background: var(--wp-hover); color: var(--wp-text-2); }
	.rs-dot :global(.cv) { width: 100%; height: 100%; }
	.rs-dot :global(.ic) { width: 16px; height: 16px; }
	.rs-off { display: grid; place-items: center; flex: none; width: 30px; height: 36px; margin-left: 2px; border-radius: 999px; color: var(--wp-text-2); }
	.rs-off :global(.ic) { width: 16px; height: 16px; }
	@media (hover: hover) and (pointer: fine) { .rs-off:hover { color: var(--wp-text); } .rs-go:hover b { text-decoration: underline; text-underline-offset: 2px; } }
	.lk-input:focus-visible { outline: 2px solid var(--wp-accent, currentColor); outline-offset: 1px; }
</style>
