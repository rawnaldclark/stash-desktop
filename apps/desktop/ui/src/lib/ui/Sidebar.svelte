<!-- Sidebar (L: labelled, M: a 72 px rail). Navigation (the four tabs, then the library's own pages as rows just like
     them), then your library (SideLibrary.svelte): one list as Spotify's, with kind chips, a search, a sort and a density;
     Liked songs, the sidebar's pins, then everything else; folders open in place, a playlist is carried onto a folder with
     the mouse, and a right-click on a row opens its menu. -->
<script lang="ts">
	import { page } from '$app/state';
	import Logo from '../brand/Logo.svelte';
	import Icon from './Icon.svelte';
	import NavIcon, { type NavIconName } from './NavIcon.svelte';
	import SideLibrary from './SideLibrary.svelte';
	import { ui } from './state.svelte';
	import { isCollection } from '../desktop/library-sections';
	import { SESSIONS_ENABLED } from '../sessions/flag';
	import { NF } from '../desktop/unfound.svelte';
	import { T } from '../desktop/youtube.svelte';
	import type { IconName } from './icons';

	// Home and Library (the owner, 12-02: Search is the header's box, Settings the header's button at its end).
	const nav: [string, string, NavIconName][] = [
		['/', 'Home', 'home'],
		['/library', 'Library', 'library']
	];
	/** The collections are rows of their own below (Liked songs, History…): on theirs, Library is not lit too. */
	const onTab = (t: string) => page.url.pathname === '/library' && page.url.searchParams.get('tab') === t;
	const here = (href: string) =>
		href === '/' ? page.url.pathname === '/' : href === '/library' ? page.url.pathname.startsWith('/library') && !isCollection(page.url.searchParams.get('tab')) : page.url.pathname.startsWith(href);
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
</script>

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
	<SideLibrary />
</aside>
