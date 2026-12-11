<!-- The quick grid at the top of Home (Spotify's shortcuts): four across, two down. The listener's pins come first, in the order
     they were pinned, then the albums played lately fill what is left (up to eight). A tile opens its list; on hover or focus it shows
     a play button and a pin (unpin, on a pinned tile). Nothing pinned and nothing played: no grid. What a pin points at is looked up
     here each time (pins.ts keeps only kind and id), and a pin whose target is gone is simply not shown. -->
<script lang="ts">
	import { untrack } from 'svelte';
	import { browse, player, tubeItem } from '../app';
	import type { Artwork, LibraryItem } from '../api';
	import { M } from '../desktop/mixes.svelte';
	import { LIB_REF, LIBRARY_SOURCE, albumHref, toLibraryItem } from '../identity';
	import Cover from '../ui/Cover.svelte';
	import Icon from '../ui/Icon.svelte';
	import Tile from '../ui/Tile.svelte';
	import { L, ui } from '../ui/state.svelte';
	import { H } from './pins.svelte';
	import { fillSlots, recentAlbums, resolvePins, type AlbumMeta, type PinRef } from './pins';

	/** What a tile needs to draw and to play: `items` (a playlist's songs) draw a mosaic, `artwork` one cover, `liked` the heart. */
	type Shown = { title: string; href: string; liked?: boolean; items?: LibraryItem[]; cover?: string; artwork?: Artwork[]; album?: AlbumMeta };

	const albumShown = (r: Extract<PinRef, { kind: 'album' }>, m: AlbumMeta): Shown => ({ title: m.title, href: albumHref({ sourceId: r.source, id: r.id }), artwork: m.artwork, album: m });

	function find(r: PinRef): Shown | undefined {
		switch (r.kind) {
			case 'liked':
				return { title: 'Liked songs', href: '/library?tab=likes', liked: true };
			case 'playlist': {
				const p = L.playlists.find((x) => x.id === r.id);
				return p && { title: p.name, href: `/playlist/${p.id}`, items: p.items, cover: p.cover };
			}
			case 'mix': {
				// Stash's own mixes are YouTube Music songs: not on offer offline or on local files only.
				const m = ui.local || ui.offline ? undefined : M.list.find((x) => x.id === r.id && x.songs.length);
				return m && { title: m.title, href: `/mix/${m.id}`, items: m.songs.map(tubeItem) };
			}
			case 'album': {
				const m = H.album(r.source, r.id);
				return m && albumShown(r, m);
			}
		}
	}

	// The pinned albums' names and covers are asked of their sources (once each).
	$effect(() => {
		void H.list;
		untrack(() => H.loadAlbums());
	});

	/** What this computer played lately (not another device's; on local files only, just files here). */
	const recent = $derived(
		recentAlbums(L.history, (h) => !h.origin && (!ui.local || !!h.item.saved)).map((a) => ({ ref: a.ref, found: albumShown(a.ref as Extract<PinRef, { kind: 'album' }>, a.found) }))
	);
	const slots = $derived(fillSlots(resolvePins(H.list, find), recent));

	/** Plays what a tile opens, from its first song. */
	async function play(r: PinRef, s: Shown) {
		let items: LibraryItem[] | undefined = s.items;
		if (s.liked) items = L.likes;
		else if (r.kind === 'album') {
			const { source } = r;
			try {
				const a = await browse.album(source, r.id);
				items = a.tracks.map((t) => (source === LIBRARY_SOURCE ? toLibraryItem(t, { [LIB_REF]: t.id }, Date.now(), source) : { ...toLibraryItem(t, { [source]: t.id }, 0, source), here: false }));
			} catch {
				ui.toast('Couldn’t open that album. Try again in a moment.');
				return;
			}
		}
		if (!items?.length) {
			ui.toast(`There is nothing to play in ${s.title} yet`);
			return;
		}
		void player.playItems(items, 0, { from: s.title });
	}
</script>

{#if slots.length}
	<ul class="hp-grid" aria-label="Pinned and recently played">
		{#each slots as s (s.key)}
			<li class="hp-t" class:pinned={s.pinned}>
				{#if s.found.items || s.found.liked}
					<Tile items={s.found.items} cover={s.found.cover} liked={s.found.liked} seed={s.found.title} />
				{:else}
					<Cover artwork={s.found.artwork} seed={s.found.title} min={120} class="cv" />
				{/if}
				<b>{s.found.title}</b>
				<a class="hp-hit" href={s.found.href} aria-label={s.found.title}></a>
				<button type="button" class="more hp-pin" class:on={s.pinned} aria-label={s.pinned ? `Unpin ${s.found.title} from Home` : `Pin ${s.found.title} to Home`} aria-pressed={s.pinned} title={s.pinned ? 'Unpin from Home' : 'Pin to Home'} onclick={() => H.toggle(s.ref, s.found.album)}>
					<Icon name="push_pin" />
				</button>
				<button type="button" class="play hp-play" aria-label="Play {s.found.title}" title="Play" onclick={() => void play(s.ref, s.found)}>
					<Icon name="play_arrow" />
				</button>
			</li>
		{/each}
	</ul>
{/if}
