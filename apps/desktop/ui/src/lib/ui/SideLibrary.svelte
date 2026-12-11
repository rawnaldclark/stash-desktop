<!-- The sidebar's library, one list as Spotify's (the owner's pick, option A): "Your library" with Create, kind chips (one at a
     time; pressed again, or the ×, shows everything), a search in the list, the sort and the density (Compact, List, Grid).
     Then Liked songs, the sidebar's pins, and everything else as sorted; a folder opens in place to show its playlists, a
     playlist is carried onto a folder with the mouse, and every row has its right-click menu. Folded to the rail, the same
     list as covers. The choices are kept on this computer; the rules are in side-library.ts. -->
<script lang="ts">
	import { page } from '$app/state';
	import { tick, untrack } from 'svelte';
	import { library, tubeItem } from '../app';
	import type { Artwork, LibraryItem, Playlist, PlaylistFolder } from '../api';
	import * as core from '../core';
	import { atEvent, folderMenu, moveTo, newMenu, playlistMenu, playlistsWord, under } from '../desktop/playlist-folders';
	import { M } from '../desktop/mixes.svelte';
	import { S, pinMenu } from '../home/pins.svelte';
	import { pinKey, type AlbumMeta } from '../home/pins';
	import { albumHref, artistHref, LIBRARY_SOURCE } from '../identity';
	import { carry } from './carry';
	import Cover from './Cover.svelte';
	import { songs } from './format';
	import Icon from './Icon.svelte';
	import type { IconName } from './icons';
	import NavIcon from './NavIcon.svelte';
	import { SD } from './side-data.svelte';
	import {
		arrange,
		artistsAdded,
		CHIPS,
		currentKey,
		DENSITIES,
		densityAt,
		folderEntry,
		gridCols,
		lastPlayed,
		NARROW,
		parsePrefs,
		playsOf,
		PREFS_KEY,
		pressChip,
		rowOf,
		serializePrefs,
		serviceMix,
		shutFolderOf,
		SORTS,
		stepTo,
		subLine,
		upToRows,
		type Chip,
		type Density,
		type Entry,
		type Node,
		type Prefs,
		type Sort
	} from './side-library';
	import { isMix } from './sidebar-groups';
	import { L, LS, ui } from './state.svelte';
	import Tile from './Tile.svelte';
	import { SIDE } from './widths';

	/** What a row is, for drawing it and opening it. */
	type Of =
		| { t: 'liked' }
		| { t: 'playlist'; p: Playlist }
		| { t: 'mix'; id: string; items: LibraryItem[] }
		| { t: 'album'; source: string; id: string; meta: AlbumMeta }
		| { t: 'artist'; source: string; id: string; art?: Artwork[]; ini: string }
		| { t: 'folder'; f: PlaylistFolder; covers: LibraryItem[] };
	type E = Entry<Of>;
	type N = Node<Of>;

	// ------------------------------------------------------------------------------------------------ the choices
	let prefs = $state<Prefs>(parsePrefs(LS.get(PREFS_KEY)));
	function choose(next: Partial<Prefs>) {
		prefs = { ...prefs, ...next };
		LS.set(PREFS_KEY, serializePrefs(prefs));
	}
	let q = $state('');
	let finding = $state(false);
	let findEl = $state<HTMLInputElement>();
	let findBtn = $state<HTMLButtonElement>();

	/** The sidebar's width now: the rail, narrow (no kinds in the lines, a "+" for Create), or room for a grid of 2 or 3. */
	const W = $derived(ui.cols.side);
	const rail = $derived(W <= SIDE.rail);
	const narrow = $derived(W < NARROW);
	const cols = $derived(gridCols(W));
	const density = $derived(densityAt(prefs.density, W));
	/** Folded by the listener in a window wide enough to unfold it (under 1100 px the rail stays). */
	const canUnfold = $derived(ui.sideFolded && ui.size === 'l');

	// ------------------------------------------------------------------------------------------------ what is in the list
	const plays = $derived(playsOf(L.history));
	const folderIds = $derived(new Set(L.folders.map((f) => f.id)));
	/** A mix: one that follows another (a shared mix, a YouTube Music list), or one a service made for the listener (its id says). */
	const mixy = (p: Playlist) => isMix(p) || (!p.rules && serviceMix(p.external));
	const playlistE = $derived(
		L.playlists.map(
			(p): E => ({
				key: `playlist:${p.id}`,
				kind: mixy(p) ? 'mix' : 'playlist',
				name: p.name,
				word: p.rules ? 'Smart playlist' : p.followsTube ? 'YouTube Music' : mixy(p) ? 'Mix' : 'Playlist',
				songs: p.items.length,
				added: p.createdAt,
				played: lastPlayed(p.items, plays.songs),
				kept: !!p.download,
				folder: p.folder !== undefined && folderIds.has(p.folder) ? p.folder : undefined,
				of: { t: 'playlist', p }
			})
		)
	);
	/** Stash's own mixes (Daily Discover, Recommended by Last.fm): YouTube Music's songs, so not on the listener's own files
	 *  only, nor offline. They are made each day, so they have no "added". */
	const mixE = $derived(
		ui.local || ui.offline
			? []
			: M.list
					.filter((m) => m.songs.length)
					.map((m): E => {
						const items = m.songs.map(tubeItem);
						return { key: `mix:${m.id}`, kind: 'mix', name: m.title, word: 'Mix', songs: items.length, played: lastPlayed(items, plays.songs), of: { t: 'mix', id: m.id, items } };
					})
	);
	const artOf = (art: string | null): Artwork[] | undefined => {
		const url = core.artUrl(art);
		return url ? [{ url }] : undefined;
	};
	const albumE = $derived(
		(SD.albums ?? []).map((a): E => {
			const key = `album:${LIBRARY_SOURCE}/${a.id}`;
			const meta: AlbumMeta = { title: a.title, artist: a.artist, artwork: artOf(a.art) };
			return { key, kind: 'album', name: a.title, by: a.artist, songs: a.tracks, added: a.added_ms, played: plays.albums.get(key), of: { t: 'album', source: LIBRARY_SOURCE, id: String(a.id), meta } };
		})
	);
	/** Two letters for an artist with no picture ("Vince Staples" -> "VS"), as Library › Artists draws them. */
	const initials = (name: string) => name.replace(/[([{].*?[)\]}]/g, ' ').split(/\s+/).filter((w) => /\p{L}/u.test(w)).slice(0, 2).map((w) => w.match(/\p{L}/u)![0].toUpperCase()).join('');
	/** An artist came in with their newest album, when the albums are read (Recently added asks for them). */
	const artistAdded = $derived(SD.albums ? artistsAdded(SD.albums) : null);
	const artistE = $derived(
		(SD.artists ?? []).map((a): E => {
			const key = `artist:${LIBRARY_SOURCE}/${a.id}`;
			return { key, kind: 'artist', name: a.name, songs: a.tracks, added: artistAdded?.get(a.id), played: plays.artists.get(key), of: { t: 'artist', source: LIBRARY_SOURCE, id: String(a.id), art: artOf(a.art), ini: initials(a.name) } };
		})
	);
	const likedE = $derived<E>({ key: 'liked', kind: 'liked', name: 'Liked songs', songs: L.likes.length, kept: L.likedKept, of: { t: 'liked' } });
	const byKey = $derived(new Map<string, E>([...playlistE, ...mixE, ...albumE].map((e) => [e.key, e])));
	/** The sidebar's pins, in their order: what each points at is looked up each time; one whose target is gone is not shown. */
	$effect(() => {
		void S.list;
		untrack(() => S.loadAlbums());
	});
	const pinE = $derived(
		S.list.flatMap((r): E[] => {
			if (r.kind === 'liked') return []; // Liked songs have their own row, first
			const key = pinKey(r);
			const found = byKey.get(key);
			if (found) return [found];
			if (r.kind !== 'album') return [];
			const meta = S.album(r.source, r.id);
			return meta ? [{ key, kind: 'album', name: meta.title, by: meta.artist, played: plays.albums.get(key), of: { t: 'album', source: r.source, id: r.id, meta } }] : [];
		})
	);
	const folderNodes = $derived(
		L.folders.map((f) => {
			const children = playlistE.filter((e) => e.folder === f.id);
			const covers = children.flatMap((c) => (c.of.t === 'playlist' && c.of.p.items[0] ? [c.of.p.items[0]] : [])).slice(0, 4);
			return { entry: folderEntry<Of>(`folder:${f.id}`, f.name, children, { t: 'folder', f, covers }), open: !f.collapsed };
		})
	);

	// ------------------------------------------------------------------------------------------------ chips, and reading albums and artists
	/** Downloaded means nothing on the listener's own files only (every song is a file here). */
	const chip = $derived<Chip | null>(prefs.chip === 'downloaded' && ui.local ? null : prefs.chip);
	/** The chips that have something to show (the one on stays). Albums and Artists while the counts are not in yet. */
	const chips = $derived(
		CHIPS.filter((c) => {
			if (c.id === chip) return true;
			switch (c.id) {
				case 'playlists':
					return true;
				case 'mixes':
					return mixE.length > 0 || playlistE.some((e) => e.kind === 'mix');
				case 'albums':
					return !L.counts || L.counts.albums > 0;
				case 'artists':
					return !L.counts || L.counts.artists > 0;
				case 'downloaded':
					return !ui.local && (L.likedKept || playlistE.some((e) => e.kept));
			}
		})
	);
	const searching = $derived(q.trim() !== '');
	const needAlbums = $derived(chip === 'albums' || (chip === null && searching) || (chip === 'artists' && prefs.sort === 'added'));
	const needArtists = $derived(chip === 'artists' || (chip === null && searching));
	$effect(() => {
		const here = ui.local;
		const generation = L.changed;
		if (needAlbums) untrack(() => SD.loadAlbums(here, generation));
	});
	$effect(() => {
		const here = ui.local;
		const generation = L.changed;
		if (needArtists) untrack(() => SD.loadArtists(here, generation));
	});
	const reading = $derived(chip === 'albums' ? !SD.albums : chip === 'artists' ? !SD.artists : false);

	// ------------------------------------------------------------------------------------------------ the list
	const items = $derived([...playlistE, ...mixE, ...albumE, ...artistE]);
	const source = $derived({ liked: likedE, pins: pinE, items, folders: folderNodes });
	const nodes = $derived(arrange(source, { chip, sort: prefs.sort, q }));
	/** The rail: everything but albums and artists, as sorted (it has no chips and no search). */
	const railNodes = $derived(rail ? arrange(source, { chip: null, sort: prefs.sort, q: '' }) : []);
	const railTop = $derived(railNodes.filter((n) => n.entry.kind === 'liked' || n.pinned));
	const railRest = $derived(railNodes.filter((n) => !(n.entry.kind === 'liked' || n.pinned)));
	/** Where playlists dropped on the list go: out of any folder. Only while the folders are listed. */
	const foldersShown = $derived((chip === null || chip === 'playlists') && !searching);

	/** Drawn a part at a time: thousands of albums would be thousands of rows. More comes as the end nears. */
	const PAGE = 120;
	let upTo = $state(PAGE);
	const shown = $derived(upToRows(nodes, upTo));
	let scroller = $state<HTMLElement>();
	let listEl = $state<HTMLElement>();
	let viewSig = '';
	$effect(() => {
		const sig = `${chip}|${prefs.sort}|${q}`;
		if (sig === viewSig) return;
		viewSig = sig;
		untrack(() => {
			upTo = PAGE;
			if (scroller) scroller.scrollTop = 0;
		});
	});
	/** On the marker at the list's end: another part when it comes within reach, and again while it stays there. */
	function nearEnd(node: HTMLElement) {
		let gone = false;
		const io = new IntersectionObserver(
			(es) => {
				if (gone || !es.some((x) => x.isIntersecting)) return;
				upTo += PAGE;
				requestAnimationFrame(() => {
					if (gone) return;
					io.unobserve(node);
					io.observe(node);
				});
			},
			{ root: node.closest('.sl-scroll'), rootMargin: '0px 0px 600px 0px' }
		);
		io.observe(node);
		return {
			destroy() {
				gone = true;
				io.disconnect();
			}
		};
	}

	// ------------------------------------------------------------------------------------------------ the page on show
	const cur = $derived(currentKey(page.url.pathname, page.url.search));
	/** A shut folder holding what is on show: its row says so. */
	const holder = $derived(cur ? shutFolderOf(rail ? railNodes : nodes, cur) : null);
	/** What is on show comes into view once (when it is opened, and when the sidebar folds or unfolds), not at every change. */
	let broughtFor = '';
	$effect(() => {
		const k = cur;
		const el = scroller;
		const list = rail ? railNodes : nodes;
		const sig = `${k}|${rail}`;
		void shown;
		if (!k || !el || sig === broughtFor) return;
		const row = rowOf(list, k);
		if (!rail && row >= 0 && row >= untrack(() => upTo)) {
			untrack(() => (upTo = row + PAGE));
			return;
		}
		const target = row >= 0 ? k : shutFolderOf(list, k);
		if (!target) return;
		void tick().then(() => {
			const found = el.querySelector<HTMLElement>(`[data-key="${CSS.escape(target)}"]`);
			if (!found) return;
			broughtFor = sig;
			const r = found.getBoundingClientRect();
			const s = el.getBoundingClientRect();
			if (r.top < s.top || r.bottom > s.bottom) el.scrollTop += r.top - s.top - (s.height - r.height) / 2;
		});
	});

	// ------------------------------------------------------------------------------------------------ rows
	const hrefOf = (o: Of): string => {
		switch (o.t) {
			case 'liked':
				return '/library?tab=likes';
			case 'playlist':
				return `/playlist/${o.p.id}`;
			case 'mix':
				return `/mix/${o.id}`;
			case 'album':
				return albumHref({ sourceId: o.source, id: o.id });
			case 'artist':
				return artistHref({ sourceId: o.source, id: o.id });
			case 'folder':
				return '';
		}
	};
	/** A row's right-click menu (and the menu key's): a playlist's, a folder's, or pinning to Home and the sidebar. */
	function menu(e: E, ev: MouseEvent) {
		const o = e.of;
		if (o.t === 'artist') return; // an artist has no menu here (none in Library › Artists either)
		ev.preventDefault();
		if (o.t === 'playlist') playlistMenu(o.p, atEvent(ev), true);
		else if (o.t === 'folder') folderMenu(o.f, atEvent(ev));
		else if (o.t === 'liked') pinMenu({ kind: 'liked' }, e.name, atEvent(ev));
		else if (o.t === 'mix') pinMenu({ kind: 'mix', id: o.id }, e.name, atEvent(ev));
		else pinMenu({ kind: 'album', source: o.source, id: o.id }, e.name, atEvent(ev), o.meta);
	}
	/** A playlist carried onto a folder, or out of one. */
	const drop = (id: string, folder: number | null) => {
		const p = L.playlists.find((x) => x.id === id);
		if (p) moveTo(p, folder, false);
	};
	const fold = (f: PlaylistFolder) => void library.foldFolder(f.id, !f.collapsed);
	/** How many playlists each folder holds. */
	const inFolder = $derived(new Map(L.folders.map((f) => [f.id, playlistE.filter((e) => e.folder === f.id).length])));
	/** The line under a name ("Playlist · 111 songs"; narrow, the kind left out: "111 songs"); a folder's: "3 playlists". */
	function sub(e: E): { word: string | null; text: string } {
		const o = e.of;
		return o.t === 'folder' ? { word: null, text: playlistsWord(inFolder.get(o.f.id) ?? 0) } : subLine(e, songs);
	}
	const subText = (e: E) => {
		const s = sub(e);
		return s.word ? `${s.word} · ${s.text}` : s.text;
	};
	/** A playlist shown in its folder is marked when it is pinned too (it is also with the pins, at the top). */
	const pinnedToo = (e: E) => e.of.t === 'playlist' && S.has({ kind: 'playlist', id: e.of.p.id });

	// ------------------------------------------------------------------------------------------------ tools
	const sortLabel = $derived(SORTS.find((s) => s.id === prefs.sort)?.label ?? '');
	const densityIcon = (d: Density): IconName => (d === 'grid' ? 'grid_view' : d === 'compact' ? 'view_headline' : 'view_list');
	const sortIcon: Record<Sort, IconName> = { recents: 'history', added: 'library_add', az: 'sort', songs: 'queue_music' };
	function sortMenu(btn: HTMLElement) {
		ui.openChoices({
			...under(btn),
			label: 'Sort and view your library',
			choices: [
				...SORTS.map((s, i) => ({ icon: sortIcon[s.id], label: s.label, checked: prefs.sort === s.id, run: () => choose({ sort: s.id }), head: i === 0 ? 'Sort by' : undefined })),
				...DENSITIES.map((d, i) => ({ icon: densityIcon(d.id), label: d.label, checked: prefs.density === d.id, run: () => choose({ density: d.id }), head: i === 0 ? 'View as' : undefined }))
			]
		});
	}
	let chipsEl = $state<HTMLElement>();
	function setChip(next: Chip | null) {
		choose({ chip: next });
		// The × goes once nothing is chosen: the first chip takes the focus it had.
		if (next === null) void tick().then(() => chipsEl?.querySelector<HTMLElement>('.sl-chip')?.focus());
	}
	/** The chips fade out at an end that has more past it. `key` changes as the chips do. */
	let moreL = $state(false);
	let moreR = $state(false);
	function edges(node: HTMLElement, _key: string) {
		const look = () => {
			const more = node.scrollWidth - node.clientWidth;
			moreL = node.scrollLeft > 1;
			moreR = node.scrollLeft < more - 1;
		};
		const ro = new ResizeObserver(look);
		ro.observe(node);
		node.addEventListener('scroll', look, { passive: true });
		look();
		return {
			update(_next: string) {
				void tick().then(look);
			},
			destroy() {
				ro.disconnect();
				node.removeEventListener('scroll', look);
			}
		};
	}
	/** A mouse wheel turns the chips that do not fit. */
	function wheelChips(e: WheelEvent) {
		const el = e.currentTarget as HTMLElement;
		if (el.scrollWidth <= el.clientWidth || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return;
		e.preventDefault();
		el.scrollLeft += e.deltaY;
	}
	async function openFind() {
		if (canUnfold) ui.foldSide(false);
		finding = true;
		await tick();
		findEl?.focus();
	}
	function findKey(e: KeyboardEvent) {
		if (e.key === 'Escape') {
			e.preventDefault();
			e.stopPropagation();
			if (q) q = '';
			else {
				finding = false;
				void tick().then(() => findBtn?.focus());
			}
		} else if (e.key === 'ArrowDown') {
			const first = listEl?.querySelector<HTMLElement>('[data-nav]');
			if (first) {
				e.preventDefault();
				first.focus();
			}
		}
	}
	/** The field goes back to its button when left empty. */
	function findBlur() {
		if (!q.trim()) {
			q = '';
			finding = false;
		}
	}

	// ------------------------------------------------------------------------------------------------ the keys
	const NAV_KEYS = new Set(['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End']);
	function navKey(e: KeyboardEvent) {
		if (!NAV_KEYS.has(e.key) || e.altKey || e.ctrlKey || e.metaKey || !listEl) return;
		const all = [...listEl.querySelectorAll<HTMLElement>('[data-nav]')];
		const at = all.indexOf(document.activeElement as HTMLElement);
		if (at < 0) return;
		const me = all[at];
		// In a list, Right opens a folder and Left shuts it; Left from a playlist in a folder goes up to the folder.
		if (density !== 'grid' && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
			e.preventDefault();
			const open = me.getAttribute('aria-expanded');
			if (open !== null && (open === 'true') !== (e.key === 'ArrowRight')) me.click();
			else if (e.key === 'ArrowLeft' && me.dataset.in) listEl.querySelector<HTMLElement>(`[data-key="folder:${me.dataset.in}"]`)?.focus();
			return;
		}
		const to = stepTo(
			all.map((el) => el.getBoundingClientRect()),
			at,
			e.key as 'ArrowUp' | 'ArrowDown' | 'ArrowLeft' | 'ArrowRight' | 'Home' | 'End'
		);
		e.preventDefault();
		if (to >= 0) all[to].focus();
	}

	// ------------------------------------------------------------------------------------------------ the rail's names
	let tip = $state<{ name: string; sub: string; x: number; y: number } | null>(null);
	function tipOn(e: E, ev: Event) {
		const r = (ev.currentTarget as HTMLElement).getBoundingClientRect();
		tip = { name: e.name, sub: subText(e), x: r.right + 10, y: r.top + r.height / 2 };
	}
	const tipOff = () => (tip = null);
</script>

{#snippet cover(e: E, big = false)}
	{@const o = e.of}
	{#if o.t === 'liked'}
		<Tile liked />
	{:else if o.t === 'playlist'}
		<Tile items={o.p.items} cover={o.p.cover} seed={e.name} />
	{:else if o.t === 'mix'}
		<Tile items={o.items} seed={e.name} />
	{:else if o.t === 'album'}
		<span class="tile" aria-hidden="true"><Cover artwork={o.meta.artwork} seed={e.name} min={big ? 240 : 80} class="cv" /></span>
	{:else if o.t === 'artist'}
		<span class="tile round" aria-hidden="true"><Cover artwork={o.art} seed={e.name} min={big ? 240 : 80} class="cv" ini={o.ini} /></span>
	{:else if big && o.covers.length}
		<span class="tile sl-fmos" aria-hidden="true">{#each o.covers as c, n (n)}<Cover artwork={c.artwork} seed={c.title} min={60} class="cv" />{/each}</span>
	{:else}
		<span class="tile fold-tile" aria-hidden="true"><Icon name={o.f.collapsed ? 'folder' : 'folder_open'} /></span>
	{/if}
{/snippet}

{#snippet marks(e: E, pin: boolean)}
	{#if pin}<Icon name="push_pin" class="kept-mk pin-mk" label="Pinned" />{/if}{#if e.kept}<Icon name="download" class="kept-mk" label="On this computer" />{/if}
{/snippet}

<!-- A row of the list (Compact and List), or a cover of the rail. `inside`: the folder it is shown in. -->
{#snippet row(e: E, pin: boolean, inside?: number)}
	{@const s = sub(e)}
	{@const o = e.of}
	{#if o.t === 'playlist'}
		<a class="sb-rec" class:on={cur === e.key} href={hrefOf(o)} title={rail ? undefined : e.name} aria-label={rail ? e.name : undefined} aria-current={cur === e.key ? 'page' : undefined} data-nav data-key={e.key} data-in={inside} use:carry={{ id: o.p.id, name: o.p.name, drop }} oncontextmenu={(ev) => menu(e, ev)} onmouseenter={rail ? (ev) => tipOn(e, ev) : undefined} onmouseleave={rail ? tipOff : undefined} onfocus={rail ? (ev) => tipOn(e, ev) : undefined} onblur={rail ? tipOff : undefined}>
			{@render cover(e)}
			{#if !rail}<span class="sb-t"><b>{e.name}</b><i>{@render marks(e, pin)}{#if s.word && !narrow}<span class="sl-kd">{s.word + ' · '}</span>{/if}<span class="sl-n">{s.text}</span></i></span>{/if}
		</a>
	{:else}
		<a class="sb-rec" class:on={cur === e.key} href={hrefOf(o)} title={rail ? undefined : e.name} aria-label={rail ? e.name : undefined} aria-current={cur === e.key ? 'page' : undefined} data-nav data-key={e.key} data-in={inside} oncontextmenu={(ev) => menu(e, ev)} onmouseenter={rail ? (ev) => tipOn(e, ev) : undefined} onmouseleave={rail ? tipOff : undefined} onfocus={rail ? (ev) => tipOn(e, ev) : undefined} onblur={rail ? tipOff : undefined}>
			{@render cover(e)}
			{#if !rail}<span class="sb-t"><b>{e.name}</b><i>{@render marks(e, pin)}{#if s.word && !narrow}<span class="sl-kd">{s.word + ' · '}</span>{/if}<span class="sl-n">{s.text}</span></i></span>{/if}
		</a>
	{/if}
{/snippet}

<!-- A folder in a list (or on the rail): its row opens it in place; the playlists in it follow while it is open. -->
{#snippet folder(n: N)}
	{@const o = n.entry.of}
	{#if o.t === 'folder'}
		<div class="sb-folder" data-drop-folder={o.f.id}>
			<button type="button" class="sb-rec sb-fold" class:on={cur === n.entry.key} class:holds={holder === n.entry.key} aria-expanded={!!n.open} title={rail ? undefined : n.entry.name} aria-label={rail ? n.entry.name : undefined} data-nav data-key={n.entry.key} onclick={() => fold(o.f)} oncontextmenu={(ev) => menu(n.entry, ev)} onmouseenter={rail ? (ev) => tipOn(n.entry, ev) : undefined} onmouseleave={rail ? tipOff : undefined} onfocus={rail ? (ev) => tipOn(n.entry, ev) : undefined} onblur={rail ? tipOff : undefined}>
				{@render cover(n.entry)}
				{#if !rail}<span class="sb-t"><b>{n.entry.name}</b><i>{sub(n.entry).text}</i></span><Icon name="expand_more" class="sb-chev" />{/if}
			</button>
			{#if n.open && n.children}
				{#each n.children as c (c.key)}{@render row(c, pinnedToo(c), o.f.id)}{/each}
			{/if}
		</div>
	{/if}
{/snippet}

<!-- A cover of the grid, its name under it. -->
{#snippet tile(e: E, pin: boolean, inside?: number)}
	{@const o = e.of}
	{#if o.t === 'playlist'}
		<a class="sl-gt" class:on={cur === e.key} href={hrefOf(o)} title={e.name} aria-current={cur === e.key ? 'page' : undefined} data-nav data-key={e.key} data-in={inside} use:carry={{ id: o.p.id, name: o.p.name, drop }} oncontextmenu={(ev) => menu(e, ev)}>
			{@render cover(e, true)}{#if pin}<span class="sl-pinb"><Icon name="push_pin" label="Pinned" /></span>{/if}
			<b>{e.name}</b><i>{@render marks(e, false)}{sub(e).text}</i>
		</a>
	{:else}
		<a class="sl-gt" class:on={cur === e.key} href={hrefOf(o)} title={e.name} aria-current={cur === e.key ? 'page' : undefined} data-nav data-key={e.key} data-in={inside} oncontextmenu={(ev) => menu(e, ev)}>
			{@render cover(e, true)}{#if pin}<span class="sl-pinb"><Icon name="push_pin" label="Pinned" /></span>{/if}
			<b>{e.name}</b><i>{@render marks(e, false)}{sub(e).text}</i>
		</a>
	{/if}
{/snippet}

<div class="sb-sec" data-drop-folder="">
	<span class="caps">Your library</span>
	<button type="button" class="sb-new" class:ico={narrow} aria-label="New playlist or folder" title="New playlist or folder" aria-haspopup="menu" onclick={(e) => newMenu(under(e.currentTarget))}><NavIcon name="add" />{#if !narrow}Create{/if}</button>
</div>

{#if !rail}
	<div class="sl-chips" role="group" aria-label="Show only" class:fl={moreL} class:fr={moreR} bind:this={chipsEl} use:edges={`${chip}|${chips.map((c) => c.id).join()}`} onwheel={wheelChips}>
		{#if chip}<button type="button" class="sl-chip x" aria-label="Show everything" title="Show everything" onclick={() => setChip(null)}><Icon name="close" /></button>{/if}
		{#each chips.filter((c) => !chip || c.id === chip) as c (c.id)}
			<button type="button" class="sl-chip" class:on={chip === c.id} aria-pressed={chip === c.id} onclick={() => setChip(pressChip(chip, c.id))}>{c.label}</button>
		{/each}
	</div>
	<div class="sl-tools">
		{#if finding}
			<label class="sl-find"><Icon name="search" /><input bind:this={findEl} type="search" placeholder="Search in your library" aria-label="Search in your library" maxlength="100" bind:value={q} onkeydown={findKey} onblur={findBlur} /></label>
		{:else}
			<button type="button" class="sl-ib" bind:this={findBtn} aria-label="Search in your library" title="Search in your library" onclick={() => void openFind()}><Icon name="search" /></button>
		{/if}
		{#if !(finding && narrow)}
			<button type="button" class="sl-sort" aria-haspopup="menu" aria-label="Sort and view: {sortLabel}, {DENSITIES.find((d) => d.id === density)?.label}" title="Sort and view" onclick={(e) => sortMenu(e.currentTarget)}>{#if !narrow}<span>{sortLabel}</span>{/if}<Icon name={densityIcon(density)} /></button>
		{/if}
	</div>
{/if}

<!-- svelte-ignore a11y_no_noninteractive_element_interactions (the arrow keys move between the rows and tiles, which are links and buttons) -->
<nav class="sl-scroll" class:rail aria-label="Your library" bind:this={scroller} onkeydown={navKey} onscroll={tip ? tipOff : undefined}>
	{#if rail}
		<div class="sl-rail" bind:this={listEl}>
			{#if canUnfold}<button type="button" class="sl-rtool" aria-label="Search in your library" title="Search in your library" onclick={() => void openFind()}><Icon name="search" /></button>{/if}
			{#each railTop as n (n.entry.key)}{@render row(n.entry, !!n.pinned)}{/each}
			{#if railTop.length && railRest.length}<span class="sl-rsep" aria-hidden="true"></span>{/if}
			{#each railRest as n (n.entry.key)}
				{#if n.children}{@render folder(n)}{:else}{@render row(n.entry, false)}{/if}
			{/each}
		</div>
	{:else}
		<div class="sl-list {density}" class:narrow style:--gc={cols} bind:this={listEl} data-drop-folder={foldersShown ? '' : undefined}>
			{#each shown as n (n.entry.key)}
				{#if density === 'grid'}
					{#if n.children && n.entry.of.t === 'folder'}
						{@const o = n.entry.of}
						{#if n.open}
							<div class="sl-gfold" data-drop-folder={o.f.id}>
								<button type="button" class="sb-rec sb-fold" class:on={cur === n.entry.key} aria-expanded="true" title={n.entry.name} data-nav data-key={n.entry.key} onclick={() => fold(o.f)} oncontextmenu={(ev) => menu(n.entry, ev)}>
									{@render cover(n.entry)}<span class="sb-t"><b>{n.entry.name}</b><i>{sub(n.entry).text}</i></span><Icon name="expand_more" class="sb-chev" />
								</button>
								{#if n.children.length}
									<div class="sl-list grid">{#each n.children as c (c.key)}{@render tile(c, pinnedToo(c), o.f.id)}{/each}</div>
								{/if}
							</div>
						{:else}
							<div class="sl-gwrap" data-drop-folder={o.f.id}>
								<button type="button" class="sl-gt" class:holds={holder === n.entry.key} aria-expanded="false" title={n.entry.name} data-nav data-key={n.entry.key} onclick={() => fold(o.f)} oncontextmenu={(ev) => menu(n.entry, ev)}>
									{@render cover(n.entry, true)}<b>{n.entry.name}</b><i>{sub(n.entry).text}</i>
								</button>
							</div>
						{/if}
					{:else}
						{@render tile(n.entry, !!n.pinned)}
					{/if}
				{:else if n.children}
					{@render folder(n)}
				{:else}
					{@render row(n.entry, !!n.pinned)}
				{/if}
			{/each}
			{#if shown.length < nodes.length}<div class="sl-more" use:nearEnd aria-hidden="true"></div>{/if}
		</div>
		{#if reading}
			<p class="sl-hint" role="status">{SD.failed ?? (chip === 'albums' ? 'Reading your albums…' : 'Reading your artists…')}</p>
		{:else if !nodes.length}
			<p class="sl-hint">{searching ? `Nothing in your library called “${q.trim()}”.` : 'Nothing here yet.'}</p>
		{/if}
	{/if}
</nav>

{#if tip && rail}
	<div class="sl-tip" role="tooltip" style:left="{tip.x}px" style:top="{tip.y}px">{tip.name}{#if tip.sub}<i>{tip.sub}</i>{/if}</div>
{/if}

<style>
	/* ----- the chips: one row that scrolls sideways; the one on is the text's colour, filled */
	.sl-chips { display: flex; gap: 6px; flex: none; overflow-x: auto; scrollbar-width: none; margin: 0 -12px; padding: 4px 12px 10px; }
	.sl-chips::-webkit-scrollbar { display: none; }
	.sl-chips.fr { mask-image: linear-gradient(to right, #000 calc(100% - 40px), transparent); }
	.sl-chips.fl { mask-image: linear-gradient(to left, #000 calc(100% - 40px), transparent); }
	.sl-chips.fl.fr { mask-image: linear-gradient(to right, transparent, #000 40px, #000 calc(100% - 40px), transparent); }
	.sl-chip { flex: none; display: inline-flex; align-items: center; justify-content: center; height: 32px; padding: 0 12px; border-radius: 999px; background: var(--wp-field); color: var(--wp-text); font: 500 13px/1 var(--font-body); white-space: nowrap; transition: background-color 150ms var(--ease-standard), color 150ms; }
	.sl-chip.x { width: 32px; padding: 0; }
	.sl-chip :global(.ic) { width: 16px; height: 16px; }
	.sl-chip.on { background: var(--wp-text); color: var(--wp-main); }
	:global(.wp) .sl-chip:focus-visible { outline-offset: 1px; }
	@media (hover: hover) and (pointer: fine) {
		.sl-chip:not(.on):hover { background: color-mix(in srgb, var(--wp-field) 80%, var(--wp-text) 12%); }
	}

	/* ----- search in the list, and the sort and view */
	.sl-tools { display: flex; align-items: center; gap: 4px; height: 36px; flex: none; margin-bottom: 4px; }
	.sl-ib { display: grid; place-items: center; width: 32px; height: 32px; border-radius: 50%; flex: none; color: var(--wp-text-2); transition: background-color 150ms, color 150ms; }
	.sl-ib :global(.ic), .sl-sort :global(.ic) { width: 18px; height: 18px; }
	.sl-find { flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; height: 32px; padding: 0 10px; border-radius: 8px; background: var(--wp-field); color: var(--wp-text-2); }
	.sl-find :global(.ic) { width: 16px; height: 16px; }
	.sl-find:focus-within { outline: 2px solid var(--focus); outline-offset: 2px; }
	.sl-find input { flex: 1; min-width: 0; height: 100%; border: 0; outline: 0; background: none; color: var(--wp-text); font: 400 13px/1 var(--font-body); }
	.sl-find input::placeholder { color: var(--wp-text-2); opacity: 1; }
	.sl-find input::-webkit-search-cancel-button { display: none; }
	.sl-sort { display: inline-flex; align-items: center; gap: 6px; flex: none; height: 32px; margin-left: auto; padding: 0 8px; border-radius: 8px; color: var(--wp-text-2); font: 500 13px/1 var(--font-body); white-space: nowrap; transition: background-color 150ms, color 150ms; }
	@media (hover: hover) and (pointer: fine) {
		.sl-ib:hover, .sl-sort:hover { background: var(--wp-hover); color: var(--wp-text); }
	}

	/* ----- the list: it scrolls under the tools, to the sidebar's foot */
	.sl-scroll { flex: 1 1 0; min-height: 160px; overflow: hidden auto; margin: 0 -12px -16px; padding: 0 12px 16px; scrollbar-width: thin; scrollbar-color: var(--wp-line-2) transparent; }
	.sl-list { display: grid; grid-template-columns: minmax(0, 1fr); gap: 2px; align-content: start; border-radius: 8px; }
	.sl-more { height: 1px; grid-column: 1 / -1; }
	.sl-hint { padding: 12px 6px; font: 400 13px/1.45 var(--font-body); color: var(--wp-text-2); }
	.sl-kd { white-space: nowrap; }
	.sb-fold.holds .sb-t b, .sl-gt.holds b { color: var(--acc-text); }
	/* the folder's chevron is drawn in the text's second colour (it had no fill: black on the dark sidebar) */
	.sb-fold > :global(.sb-chev) { fill: currentColor; }
	/* narrow: Create is a "+" */
	.sb-new.ico { padding: 6px; margin-left: 8px; }

	/* Compact: names only, the count at the end of the line */
	.sl-list.compact .sb-rec { height: 34px; padding: 0 8px; }
	.sl-list.compact .sb-rec > :global(.tile) { display: none; }
	.sl-list.compact .sb-t { display: flex; align-items: center; gap: 8px; }
	.sl-list.compact .sb-t b { flex: 1; min-width: 0; font-weight: 500; }
	.sl-list.compact .sb-t i { flex: none; max-width: 50%; }
	.sl-list.compact .sl-kd { display: none; }
	/* narrow: the names have the room (marks stay) */
	.sl-list.compact.narrow .sl-n { display: none; }
	.sl-list.compact :global(.sb-folder > a.sb-rec) { padding-left: 20px; }

	/* Grid: covers in two or three columns, the name and a line under each */
	.sl-list.grid { grid-template-columns: repeat(var(--gc, 2), minmax(0, 1fr)); gap: 12px 10px; padding-top: 4px; }
	.sl-gt { position: relative; display: block; min-width: 0; padding: 6px; margin: -6px; border-radius: 10px; text-align: left; color: inherit; transition: background-color 150ms var(--ease-standard); }
	.sl-gt > :global(.tile) { display: block; width: 100%; height: auto; aspect-ratio: 1; border-radius: 6px; box-shadow: 0 8px 18px -8px rgb(0 0 0 / .7); }
	.sl-gt > :global(.tile.round) { border-radius: 50%; }
	.sl-gt > :global(.tile > .cv) { display: block; width: 100%; height: 100%; }
	.sl-gt > :global(.fold-tile .ic) { width: 36%; height: 36%; }
	/* an artist is round; one with no picture has their initials in the middle */
	.sb-rec > .tile.round { border-radius: 50%; }
	.sb-rec > .tile > :global(.cv-ph[data-ini]), .sl-gt > .tile > :global(.cv-ph[data-ini]) { display: grid; }
	.sl-gt b { display: block; margin-top: 7px; overflow: clip; text-overflow: ellipsis; white-space: nowrap; font: 600 13px/1.3 var(--font-body); color: var(--wp-text); }
	.sl-gt i { display: block; overflow: clip; text-overflow: ellipsis; white-space: nowrap; font: 400 11.5px/1.3 var(--font-body); color: var(--wp-text-2); }
	.sl-gt.on b { color: var(--acc-text); }
	:global(.wp) .sl-gt:focus-visible { outline-offset: -2px; }
	@media (hover: hover) and (pointer: fine) { .sl-gt:hover { background: var(--acc-wash); } }
	.sl-pinb { position: absolute; left: 12px; top: 12px; display: grid; place-items: center; width: 22px; height: 22px; border-radius: 50%; background: color-mix(in srgb, var(--wp-side) 75%, transparent); color: var(--acc-text); }
	.sl-pinb :global(.ic) { width: 13px; height: 13px; transform: rotate(40deg); }
	/* a shut folder: the covers of its first playlists, two by two */
	.sl-gt > :global(.sl-fmos) { display: grid; grid-template-columns: 1fr 1fr; grid-template-rows: 1fr 1fr; gap: 4px; padding: 6px; }
	.sl-gt > :global(.sl-fmos .cv) { width: 100%; height: 100%; min-height: 0; border-radius: 3px; object-fit: cover; }
	.sl-gwrap { min-width: 0; border-radius: 10px; }
	/* an open folder: the whole width, its row then its playlists' covers */
	.sl-gfold { grid-column: 1 / -1; display: grid; gap: 10px; margin: 0 -6px; padding: 0 6px 12px; border-radius: 12px; background: var(--wp-hover); }
	.sl-gfold > .sl-list.grid { padding: 0 6px; }

	/* ----- the rail: the same list, covers only, names on hover and focus */
	.sl-scroll.rail { align-self: stretch; margin: 0 0 -16px; padding: 0 0 16px; scrollbar-width: none; }
	.sl-scroll.rail::-webkit-scrollbar { display: none; }
	.sl-rail { display: flex; flex-direction: column; align-items: center; gap: 2px; }
	.sl-rail :global(.sb-folder) { justify-items: center; }
	.sl-rtool { display: grid; place-items: center; flex: none; width: 44px; height: 36px; margin-bottom: 4px; border-radius: 10px; color: var(--wp-text-2); }
	@media (hover: hover) and (pointer: fine) { .sl-rtool:hover { background: var(--wp-hover); color: var(--wp-text); } }
	.sl-rsep { flex: none; width: 28px; height: 1px; margin: 6px 0; background: var(--wp-line-2); }
	.sl-tip { position: fixed; z-index: 70; transform: translateY(-50%); max-width: 280px; padding: 6px 10px; border-radius: 8px; background: var(--wp-field); border: 1px solid var(--wp-line-2); box-shadow: var(--shadow-card); font: 600 12.5px/1.3 var(--font-body); color: var(--wp-text); white-space: nowrap; overflow: clip; text-overflow: ellipsis; pointer-events: none; }
	.sl-tip i { display: block; font: 400 11.5px/1.3 var(--font-body); color: var(--wp-text-2); }
</style>
