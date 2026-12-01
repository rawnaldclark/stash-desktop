<!-- Sidebar (L: labelled, M: a 72 px rail). Navigation (the four tabs, then the library's own pages as rows just like
     them), then your library: Liked songs, then two groups led by a pile of their covers and shut until opened:
     Playlists (the folders, each folded shut or open, its playlists under it, then the playlists in none) and Mixes (the
     followed ones in no folder). A playlist is carried onto a folder with the mouse (or out
     of one, onto "Your library" or the playlists in none); right-click a playlist or a folder for its menu. -->
<script lang="ts">
	import { page } from '$app/state';
	import Logo from '../brand/Logo.svelte';
	import Icon from './Icon.svelte';
	import NavIcon, { type NavIconName } from './NavIcon.svelte';
	import Tile from './Tile.svelte';
	import { library } from '../app';
	import type { Playlist } from '../api';
	import { carry } from './carry';
	import { atEvent, folderMenu, moveTo, newMenu, playlistMenu, playlistsWord, under } from '../desktop/playlist-folders';
	import { L, LS, ui } from './state.svelte';
	import { songs } from './format';
	import { isCollection } from '../desktop/library-sections';
	import { SESSIONS_ENABLED } from '../sessions/flag';
	import { NF } from '../desktop/unfound.svelte';
	import { T } from '../desktop/youtube.svelte';
	import Pile from './Pile.svelte';
	import type { IconName } from './icons';
	import { GROUPS_KEY, isMix, mixesWord, parseOpen, pileCovers, serializeOpen, type GroupKey } from './sidebar-groups';

	// As Stash for Android's tab bar has them (Sync is the phone's own).
	const nav: [string, string, NavIconName][] = [
		['/', 'Home', 'home'],
		['/library', 'Library', 'library'],
		['/search', 'Search', 'search'],
		['/settings', 'Settings', 'settings']
	];
	/** The collections are rows of their own below (Liked songs, History…): on theirs, Library is not lit too. */
	const onTab = (t: string) => page.url.pathname === '/library' && page.url.searchParams.get('tab') === t;
	const here = (href: string) =>
		href === '/' ? page.url.pathname === '/' : href === '/library' ? page.url.pathname.startsWith('/library') && !isCollection(page.url.searchParams.get('tab')) : page.url.pathname.startsWith(href);
	const folderIds = $derived(new Set(L.folders.map((f) => f.id)));
	/** The playlists in no folder (or in one that is gone). */
	const unfiled = $derived(L.playlists.filter((p) => !p.folder || !folderIds.has(p.folder)));
	/** The ones you made or smart ones (the Playlists group), and the followed mixes in no folder (the Mixes group; a mix
	 *  you put in a folder stays in that folder). */
	const loose = $derived(unfiled.filter((p) => !isMix(p)));
	const looseMixes = $derived(unfiled.filter(isMix));
	const mine = $derived(L.playlists.filter((p) => !isMix(p)));
	const mineCovers = $derived(pileCovers(mine));
	const mixCovers = $derived(pileCovers(looseMixes));
	/** Each group is shut until opened, and stays as it was left. */
	let open = $state(parseOpen(LS.get(GROUPS_KEY)));
	const toggle = (g: GroupKey) => {
		open = { ...open, [g]: !open[g] };
		LS.set(GROUPS_KEY, serializeOpen(open));
	};
	/** The playlist on show is inside a shut group: the group's row says so. */
	const curId = $derived(page.url.pathname.startsWith('/playlist/') ? decodeURIComponent(page.url.pathname.slice(10)) : '');
	const holds = (g: GroupKey) => !open[g] && (g === 'mixes' ? looseMixes : L.playlists.filter((p) => !isMix(p))).some((p) => p.id === curId);
	/** The library's own pages, rows as the four tabs' are (Library's chips are the ways to look through everything). */
	type Page = { href: string; label: string; nav?: NavIconName; icon?: IconName; on: boolean; count?: number };
	const pages = $derived.by((): Page[] => {
		const out: Page[] = [
			{ href: '/library?tab=history', label: 'History', nav: 'history', on: onTab('history') },
			...(!ui.local ? [{ href: '/library?tab=downloads', label: 'Downloads', nav: 'downloads' as const, on: onTab('downloads') }] : []),
			{ href: '/stats', label: 'Statistics', nav: 'stats', on: page.url.pathname === '/stats' }
		];
		if (!ui.local && SESSIONS_ENABLED) out.push({ href: '/sessions', label: 'Sessions', icon: 'groups', on: page.url.pathname === '/sessions' });
		if (!ui.local && (NF.open > 0 || onTab('notfound'))) out.push({ href: '/library?tab=notfound', label: 'Not found', nav: 'search', on: onTab('notfound'), count: NF.open });
		if (!ui.local && ((T.on && T.signedIn) || onTab('youtube'))) out.push({ href: '/library?tab=youtube', label: 'YouTube Music', icon: 'library_music', on: onTab('youtube') });
		return out;
	});
	const inside = (id: number) => L.playlists.filter((p) => p.folder === id);
	/** A playlist carried onto a folder, or out of one. */
	const drop = (id: string, folder: number | null) => {
		const p = L.playlists.find((x) => x.id === id);
		if (p) moveTo(p, folder, false);
	};
</script>

{#snippet row(p: Playlist)}
	<a class="sb-rec" class:on={page.url.pathname === `/playlist/${p.id}`} href="/playlist/{p.id}" title={p.name} use:carry={{ id: p.id, name: p.name, drop }} oncontextmenu={(e) => { e.preventDefault(); playlistMenu(p, atEvent(e)); }}>
		<Tile items={p.items} seed={p.name} /><span class="sb-t"><b>{p.name}</b><i>{#if p.download}<Icon name="download" class="kept-mk" label="On this computer" />{/if}{p.rules ? 'Smart playlist' : p.followsTube ? 'YouTube Music' : p.followed ? 'Mix' : 'Playlist'} · {songs(p.items.length)}</i></span>
	</a>
{/snippet}

<aside class="side" aria-label="Sidebar">
	<div class="sb-brand">
		<Logo size="sm" />
		<button type="button" class="sb-fold-side" aria-label={ui.sideFolded ? 'Show the sidebar' : 'Fold the sidebar to icons'} title={ui.sideFolded ? 'Show the sidebar' : 'Fold the sidebar'} aria-pressed={ui.sideFolded} onclick={() => ui.foldSide(!ui.sideFolded)}><Icon name={ui.sideFolded ? 'chevron_right' : 'chevron_left'} /></button>
	</div>
	<nav class="sb-nav" aria-label="Main">
		{#each nav as [href, name, icon] (href)}
			<a class="nav-i" class:on={here(href)} {href} title={name} aria-current={here(href) ? 'page' : undefined}><NavIcon name={icon} /><span>{name}</span></a>
		{/each}
	</nav>
	<nav class="sb-nav sb-more" aria-label="Your library's pages">
		{#each pages as pg (pg.href)}
			<a class="nav-i" class:on={pg.on} href={pg.href} title={pg.count ? `${pg.label} (${pg.count.toLocaleString()})` : pg.label} aria-current={pg.on ? 'page' : undefined}>
				{#if pg.nav}<NavIcon name={pg.nav} />{:else if pg.icon}<Icon name={pg.icon} class="ni" />{/if}<span>{pg.label}</span>{#if pg.count}<em class="nav-n">{pg.count.toLocaleString()}</em>{/if}
			</a>
		{/each}
	</nav>
	<div class="sb-sec" data-drop-folder=""><span class="caps">Your library</span><button type="button" class="sb-new" aria-label="New playlist or folder" title="New playlist or folder" aria-haspopup="menu" onclick={(e) => newMenu(under(e.currentTarget))}><NavIcon name="add" />Create</button></div>
	<nav class="sb-list" aria-label="Playlists">
		<a class="sb-rec" class:on={onTab('likes')} href="/library?tab=likes" title="Liked songs">
			<Tile liked /><span class="sb-t"><b>Liked songs</b><i>{#if L.likedKept}<Icon name="download" class="kept-mk" label="On this computer" />{/if}{songs(L.likes.length)}</i></span>
		</a>
		{#if mine.length || L.folders.length}
			<button type="button" class="ag" class:holds={holds('playlists')} class:open={open.playlists} aria-expanded={open.playlists} title="Playlists" data-drop-folder="" onclick={() => toggle('playlists')}>
				<Pile covers={mineCovers} seed="Playlists" count={mine.length} />
				<span class="sb-t ag-t"><b>Playlists</b><i>{playlistsWord(mine.length)}</i></span>
				<Icon name="expand_more" class="sb-chev" />
			</button>
			{#if open.playlists}
				<div class="ag-b">
					{#each L.folders as f (f.id)}
						{@const its = inside(f.id)}
						<div class="sb-folder" data-drop-folder={f.id}>
							<button type="button" class="sb-rec sb-fold" aria-expanded={!f.collapsed} title={f.name} onclick={() => void library.foldFolder(f.id, !f.collapsed)} oncontextmenu={(e) => { e.preventDefault(); folderMenu(f, atEvent(e)); }}>
								<span class="tile fold-tile"><Icon name={f.collapsed ? 'folder' : 'folder_open'} /></span>
								<span class="sb-t"><b>{f.name}</b><i>{playlistsWord(its.length)}</i></span>
								<Icon name="expand_more" class="sb-chev" />
							</button>
							{#if !f.collapsed}
								{#each its as p (p.id)}{@render row(p)}{/each}
							{/if}
						</div>
					{/each}
					<div class="sb-loose" data-drop-folder="">
						{#each loose as p (p.id)}{@render row(p)}{/each}
					</div>
				</div>
			{/if}
		{/if}
		{#if looseMixes.length}
			<button type="button" class="ag" class:holds={holds('mixes')} class:open={open.mixes} aria-expanded={open.mixes} title="Mixes" onclick={() => toggle('mixes')}>
				<Pile covers={mixCovers} seed="Mixes" count={looseMixes.length} />
				<span class="sb-t ag-t"><b>Mixes</b><i>{mixesWord(looseMixes.length)}</i></span>
				<Icon name="expand_more" class="sb-chev" />
			</button>
			{#if open.mixes}
				<div class="ag-b">{#each looseMixes as p (p.id)}{@render row(p)}{/each}</div>
			{/if}
		{/if}
	</nav>
</aside>
