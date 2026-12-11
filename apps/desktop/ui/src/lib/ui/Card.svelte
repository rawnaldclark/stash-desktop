<!-- A card in a shelf: a cover, a mosaic or the Likes tile, a title and a line under it. A link when `href` is given (`onclick` then runs before the router follows it), else a button.
     A card that plays something and has a menu (`song`, or `menu` for a group) is a box with an invisible full-size play button and a "more"
     button on the picture's corner (on hover or focus with a mouse, always on touch), plus right-click, the menu key and a long press.
     `pin` adds a pin button on the picture's other corner (Home's pins: shown on hover or focus, and always while pinned). -->
<script lang="ts">
	import type { Artwork, LibraryItem } from '../api';
	import Cover from './Cover.svelte';
	import Icon from './Icon.svelte';
	import { openSongMenu, songMenu, type SongMenuArgs } from './song-menu';
	import Tile from './Tile.svelte';

	let {
		title,
		sub,
		href,
		onclick,
		artwork,
		items,
		cover,
		liked = false,
		label,
		song,
		menu,
		ini,
		kept = false,
		oncontext,
		pin
	}: {
		title: string;
		sub?: string;
		href?: string;
		onclick?: () => void;
		artwork?: Artwork[];
		items?: LibraryItem[];
		/** a playlist's own cover, drawn in place of the mosaic of its songs */
		cover?: string;
		liked?: boolean;
		label?: string;
		/** a song's card: the song menu */
		song?: LibraryItem;
		/** any other menu (a group of songs: `{ item, extra: { group } }`, or `{ load }` for songs fetched when it opens); wins over `song` */
		menu?: SongMenuArgs;
		/** initials for the placeholder when there is no picture */
		ini?: string;
		/** a list kept on this computer: a mark before the line under the title */
		kept?: boolean;
		/** a right-click (or the menu key) on a card that is a link: its own menu (a playlist's) */
		oncontext?: (e: MouseEvent) => void;
		/** Home's pin button: whether this is pinned, and what pressing it does */
		pin?: { on: boolean; toggle: () => void };
	} = $props();

	const args = $derived<SongMenuArgs>(menu ?? (song ? { item: song } : null));
</script>

{#snippet inner()}
	{#if items || liked}
		<Tile {items} {liked} {cover} seed={title} />
	{:else}
		<Cover {artwork} seed={title} min={240} class="cv" {ini} />
	{/if}
	<b>{title}</b>
	{#if sub || kept}<i>{#if kept}<Icon name="download" class="kept-mk" label="On this computer" />{/if}{sub ?? ''}</i>{/if}
{/snippet}

{#snippet pinBtn()}
	{#if pin}
		<button type="button" class="more card-pin" class:on={pin.on} aria-label={pin.on ? `Unpin ${title} from Home` : `Pin ${title} to Home`} aria-pressed={pin.on} title={pin.on ? 'Unpin from Home' : 'Pin to Home'} onclick={pin.toggle}>
			<Icon name="push_pin" />
		</button>
	{/if}
{/snippet}

{#if href && (args || pin)}
	<!-- svelte-ignore a11y_no_static_element_interactions (the right-click and menu key reach here from the card's own link or button) -->
	<div class="card card-m" use:songMenu={args} oncontextmenu={args ? undefined : oncontext}>
		{@render inner()}
		<a class="card-hit" {href} aria-label={label ?? title} {onclick}></a>
		{#if args}
			<button type="button" class="more card-more" aria-label="More for {title}" aria-haspopup="menu" onclick={(e) => openSongMenu(args, e.currentTarget)}>
				<Icon name="more_horiz" />
			</button>
		{/if}
		{@render pinBtn()}
	</div>
{:else if href}
	<a class="card" {href} aria-label={label} {onclick} oncontextmenu={oncontext}>{@render inner()}</a>
{:else if args || pin}
	<!-- svelte-ignore a11y_no_static_element_interactions (the right-click and menu key reach here from the card's own link or button) -->
	<div class="card card-m" use:songMenu={args} oncontextmenu={args ? undefined : oncontext}>
		{@render inner()}
		<button type="button" class="card-hit" {onclick} aria-label={label ?? title}></button>
		{#if args}
			<button type="button" class="more card-more" aria-label="More for {title}" aria-haspopup="menu" onclick={(e) => openSongMenu(args, e.currentTarget)}>
				<Icon name="more_horiz" />
			</button>
		{/if}
		{@render pinBtn()}
	</div>
{:else}
	<button type="button" class="card" {onclick} aria-label={label}>{@render inner()}</button>
{/if}
