<script lang="ts">
	import PhoneTransfer from '../lib/desktop/PhoneTransfer.svelte';
	import '../lib/styles/tokens.css';
	import '../lib/styles/base.css';
	import '../lib/styles/shell.css';
	import '../lib/styles/views.css';
	import '../lib/styles/fullscreen.css';
	import { onMount, type Component } from 'svelte';
	import { afterNavigate, beforeNavigate, goto } from '$app/navigation';
	import { page } from '$app/state';
	import { player, problems, readOffline } from '../lib/app';
	import { measuring, nativeFrame } from '../lib/core';
	import { closeTop } from '../lib/ui/back';
	import Header from '../lib/ui/Header.svelte';
	import NowPlaying from '../lib/ui/NowPlaying.svelte';
	import Panel from '../lib/ui/Panel.svelte';
	import PlayerBar from '../lib/ui/PlayerBar.svelte';
	import Sidebar from '../lib/ui/Sidebar.svelte';
	import Resizer from '../lib/ui/Resizer.svelte';
	import TitleBar from '../lib/ui/TitleBar.svelte';
	import CommandPalette from '../lib/ui/CommandPalette.svelte';
	import KeysSheet from '../lib/ui/KeysSheet.svelte';
	import { sectionForKey } from '../lib/desktop/library-sections';
	import SmartEditor from '../lib/desktop/SmartEditor.svelte';
	import DeleteSongs from '../lib/desktop/DeleteSongs.svelte';
	import EditTags from '../lib/desktop/EditTags.svelte';
	import FillTags from '../lib/desktop/FillTags.svelte';
	import BringIn from '../lib/desktop/BringIn.svelte';
	import Toast from '../lib/ui/Toast.svelte';
	import { R } from '../lib/desktop/radio.svelte';
	import PickBar from '../lib/ui/PickBar.svelte';
	import ChoiceMenu from '../lib/ui/ChoiceMenu.svelte';
	import Wash from '../lib/ui/Wash.svelte';
	import { coverOf } from '../lib/ui/format';
	import { hideBrokenPictures } from '../lib/ui/broken-pictures';
	import { keepPlace } from '../lib/ui/keep-place';
	import { NF } from '../lib/desktop/unfound.svelte';
	import { DEFAULT_PALETTE, forScheme, loadPalette, paletteStyle, wordmarkInk, type Palette } from '../lib/ui/palette';
	import { S, ui } from '../lib/ui/state.svelte';
	import { communityHome } from '../lib/community/home.svelte';
	import { cameToFront, readAccount } from '../lib/account/live.svelte';
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();

	let header = $state<{ focusSearch(): void }>();
	/** The song menu: its own chunk, fetched when the window is idle (or the first time a menu opens, if that is sooner). */
	let ContextMenu = $state<Component | null>(null);
	// A load cut short (a navigation) is retried by the next open; it must not surface as an unhandled rejection.
	const loadMenu = () => void import('../lib/ui/ContextMenu.svelte').then((m) => (ContextMenu = m.default as Component)).catch(() => {});
	$effect(() => {
		if (ui.menu && !ContextMenu) loadMenu();
	});
	/** The whole-window sign-in (lib/account/AccountFlow.svelte): its own chunk, fetched the first time it opens. */
	let AccountFlow = $state<Component | null>(null);
	$effect(() => {
		if (ui.accountFlow && !AccountFlow) void import('../lib/account/AccountFlow.svelte').then((m) => (AccountFlow = m.default as Component)).catch(() => {});
	});
	/** Post to Community: its own chunk, fetched the first time it opens. */
	let PostDialog = $state<Component | null>(null);
	$effect(() => {
		if (ui.posting && !PostDialog)
			void import('../lib/community/PostDialog.svelte').then(
				(m) => (PostDialog = m.default as Component),
				() => (ui.posting = false)
			);
	});
	/** Home layout (lib/home/HomeLayoutSheet.svelte): its own chunk, fetched the first time it opens. */
	let HomeLayout = $state<Component | null>(null);
	$effect(() => {
		if (ui.layout && !HomeLayout)
			void import('../lib/home/HomeLayoutSheet.svelte').then(
				(m) => (HomeLayout = m.default as Component),
				() => (ui.layout = false)
			);
	});
	let palette = $state<Palette>(DEFAULT_PALETTE);
	let mainEl = $state<HTMLElement>();
	// The scrolling column is <main>, not the window, so Kit's own scroll reset does not reach it: Back and Forward land where the
	// listener was (ui/keep-place.ts), and a new page starts at the top.
	keepPlace(() => mainEl);
	afterNavigate((nav) => {
		if (nav.type !== 'popstate' && mainEl) mainEl.scrollTop = 0;
		ui.waited(); // "Finding …" is over, or the listener has gone elsewhere
	});
	// Back with a sheet or a menu open closes it, and the page stays (ui/back.ts).
	beforeNavigate((nav) => {
		if (nav.type === 'popstate' && closeTop(ui)) nav.cancel();
	});

	const np = $derived(page.url.pathname === '/now');
	/** Now playing while tuned in to a session: the room, full screen (lib/sessions/RoomFull.svelte, the Sessions chunk). */
	let RoomFull = $state<Component | null>(null);
	const roomFull = $derived(np && !!S.v.listening);
	$effect(() => {
		if (roomFull && !RoomFull) void import('../lib/sessions/RoomFull.svelte').then((m) => (RoomFull = m.default as Component)).catch(() => {});
	});
	/** The mini player's window: the page alone, none of the full window around it. */
	const mini = $derived(page.url.pathname === '/mini');
	/** In the desktop shell on Windows and Linux: the window has no system frame, so it draws its own top bar ([TitleBar]).
	 *  On macOS the window keeps the system's frame (the shell says so, `nativeFrame`), and the page draws none. */
	const framed = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window && !measuring && !nativeFrame;
	const size = $derived(ui.size);
	const hasBar = $derived(!!S.v.current);
	const panelCollapsed = $derived(!ui.panelOpen && !ui.sheetMode);

	$effect(() => {
		ui.np = np;
		if (np) ui.sheet = false;
	});
	// The header box shows the query only on the Search page (and while the window measures itself, where it filters the list in place).
	$effect(() => {
		if (!measuring && !page.url.pathname.startsWith('/search')) ui.q = '';
	});

	// Album colour: extracted when the cover can be read; otherwise the Stash-purple default stays.
	let token = 0;
	const cover = $derived(coverOf(S.v.current, 200)); // a derived, so the effect below runs per song, not per state tick
	$effect(() => {
		const url = cover;
		const mine = ++token;
		if (!url) {
			palette = DEFAULT_PALETTE;
			return;
		}
		void loadPalette(url).then((p) => {
			if (mine === token) palette = p ?? DEFAULT_PALETTE;
		});
	});

	// The wordmark takes the song's mood colour while it plays (a contrast-checked tint of its plain ink), and its plain ink otherwise.
	const wmInk = $derived(wordmarkInk(S.v.playing && S.v.current ? palette : null, ui.light));

	const docTitle = $derived(S.v.current ? `${S.v.current.title} · ${S.v.current.artist} | Stash` : 'Stash');
	$effect(() => {
		// A measured window names itself when it is done ("Stash (measured)", Library › Songs): the title is left alone.
		if (!measuring) document.title = docTitle;
	});

	// The last song that could not be played, and why: said each time one could not be (the same message twice too).
	let lastError: string | null = null;
	let lastErrors = 0;
	$effect(() => {
		const e = S.v.error;
		const n = S.v.errors ?? 0;
		if (e && (e !== lastError || n !== lastErrors)) {
			const said = /[.!?]$/.test(e) ? e : `${e}.`;
			ui.toast(said);
			// A song that could not be played may now be known not to play: then the message offers to find it.
			const id = S.v.errorId;
			void NF.refresh().then(() => {
				if (id == null || !NF.marked.has(id) || ui.toastText !== said) return;
				ui.toast(said, { label: 'Find it', run: () => void NF.show(id) });
			});
		}
		lastError = e;
		lastErrors = n;
	});
	// The core has no audio engine: said once, with its reason (Settings › Sound keeps saying it).
	let saidNoSound = false;
	$effect(() => {
		if (S.v.available || saidNoSound) return;
		saidNoSound = true;
		ui.toast(`No sound: ${S.v.reason ?? 'the player is not available'}.`);
	});
	// Something the listener asked for was refused: the core's own words.
	$effect(() =>
		problems.subscribe((p) => {
			if (p) ui.toast(p.text);
		})
	);

	onMount(() => hideBrokenPictures(document));

	onMount(() => {
		if (!measuring) void NF.refresh();
		if (!measuring) void R.refresh();
		void readOffline();
		// Whether Community is on decides whether the menus offer to post to it.
		if (!measuring && !mini) void communityHome.load();
		// Stash accounts: what the core says of the account (the pill, Settings), and a mirror run each time the window comes to
		// the front (the core keeps it to one every 30 s).
		if (!measuring && !mini) void readAccount();
		const front = () => {
			if (!document.hidden) void cameToFront();
		};
		if (!measuring && !mini) {
			window.addEventListener('focus', front);
			document.addEventListener('visibilitychange', front);
		}
		// Measuring: the whole library's list is what is measured.
		if (measuring && !(page.url.pathname === '/library' && page.url.searchParams.get('tab') === 'songs')) void goto('/library?tab=songs', { replaceState: true });
		const idle = (window as Window & { requestIdleCallback?: (f: () => void, o?: { timeout: number }) => number }).requestIdleCallback;
		const later = () => {
			void import('../lib/ui/UpNext.svelte').catch(() => {}); // warm: the panel's Up next opens without a wait
			if (!ContextMenu) loadMenu();
		};
		if (!measuring) {
			if (idle) idle(later, { timeout: 4000 });
			else setTimeout(later, 1500);
		}
		const root = document.querySelector('.wp') as HTMLElement;
		const ro = new ResizeObserver(() => {
			ui.w = root.clientWidth;
			ui.h = root.clientHeight;
		});
		ro.observe(root);
		ui.w = root.clientWidth;
		ui.h = root.clientHeight;
		const rm = matchMedia('(prefers-reduced-motion: reduce)');
		const lt = matchMedia('(prefers-color-scheme: light)');
		const sync = () => {
			ui.reduced = rm.matches;
			ui.systemLight = lt.matches;
		};
		sync();
		rm.addEventListener('change', sync);
		lt.addEventListener('change', sync);
		return () => {
			window.removeEventListener('focus', front);
			document.removeEventListener('visibilitychange', front);
			ro.disconnect();
			rm.removeEventListener('change', sync);
			lt.removeEventListener('change', sync);
		};
	});

	function typing(t: EventTarget | null) {
		const el = t as HTMLElement | null;
		if (!el) return false;
		const tag = el.tagName;
		return tag === 'TEXTAREA' || tag === 'SELECT' || el.isContentEditable || (tag === 'INPUT' && !['range', 'checkbox', 'radio', 'button'].includes((el as HTMLInputElement).type));
	}
	function interactive(t: EventTarget | null) {
		const el = t as HTMLElement | null;
		if (!el) return false;
		return ['BUTTON', 'A', 'INPUT', 'SUMMARY', 'SELECT'].includes(el.tagName) || ['slider', 'menuitem', 'tab', 'switch', 'checkbox'].includes(el.getAttribute('role') ?? '');
	}

	function onkey(e: KeyboardEvent) {
		// The sign-in has the whole window: no shortcut reaches what is under it.
		if (ui.accountFlow) return;
		// Ctrl+K (Cmd+K on a Mac): the command palette, from anywhere.
		if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'k' && !mini) {
			e.preventDefault();
			ui.palette = !ui.palette;
			return;
		}
		// Ctrl+1 to Ctrl+6: Library's sections. Ctrl+,: Settings. Alt+Left and Alt+Right: back and forward; with something open over the
		// page Alt+Left closes that, as Back does (in a box with text it moves by a word there).
		const dialog = ui.palette || ui.keys || !!ui.smart || !!ui.editing || !!ui.deleting || ui.filling || ui.posting || ui.layout || !!ui.menu || !!ui.choices;
		if (dialog && e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && e.key === 'ArrowLeft' && !e.defaultPrevented && !typing(e.target)) {
			e.preventDefault();
			closeTop(ui);
			return;
		}
		if (!mini && !dialog && !e.defaultPrevented) {
			if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey) {
				const section = sectionForKey(e.key);
				if (section || e.key === ',') {
					e.preventDefault();
					void goto(section ? `/library?tab=${section}` : '/settings');
					return;
				}
			}
			if (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
				e.preventDefault();
				if (e.key === 'ArrowLeft') history.back();
				else history.forward();
				return;
			}
		}
		if (e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey) return;
		if (e.key === '/' && !typing(e.target)) {
			e.preventDefault();
			header?.focusSearch();
			return;
		}
		// ?: every key the window answers to.
		if (e.key === '?' && !typing(e.target) && !mini && !dialog) {
			e.preventDefault();
			ui.keys = true;
			return;
		}
		if (typing(e.target) || ui.menu) return;
		if (e.key === ' ' || e.code === 'Space') {
			if (interactive(e.target)) return;
			e.preventDefault();
			player.toggle();
		} else if ((e.key === 'ArrowLeft' || e.key === 'ArrowRight') && !interactive(e.target)) {
			e.preventDefault();
			if (e.shiftKey) {
				if (e.key === 'ArrowRight') player.next();
				else player.prev();
			} else player.seek(Math.max(0, Math.min(S.v.durationMs, player.position() + (e.key === 'ArrowRight' ? 5000 : -5000))));
		} else if ((e.key === 'ArrowUp' || e.key === 'ArrowDown') && e.shiftKey) {
			e.preventDefault();
			player.setVolume(Math.max(0, Math.min(1, S.v.volume + (e.key === 'ArrowUp' ? 0.05 : -0.05))));
		}
	}
</script>

<svelte:window onkeydown={onkey} />

{#if mini}
	<div class="wp stage wp-frame" style={paletteStyle(palette, ui.light)}>{@render children()}</div>
{:else}
<div class="wp stage wp-frame" class:framed style="{paletteStyle(palette, ui.light)};--wm-ink:{wmInk}" data-size={size}>
	<a class="skip" href="#main">Skip to content</a>
	{#if framed}<TitleBar />{/if}
	<div class="wp-g" class:np class:pn-none={panelCollapsed && !np} class:has-bar={hasBar} class:rail={ui.sideFolded} style="--sw-u:{ui.cols.side}px;--qw-u:{ui.cols.queue}px">
		{#if !np}<Sidebar />{/if}
		{#if !np}<Header bind:this={header} />{/if}
		<main class="main" id="main" tabindex="-1" bind:this={mainEl}>
			<div class="main-in">
				<Wash palette={forScheme(palette, ui.light)} />
				<!-- The first time Stash opens: bringing in the music on the listener's phone (or another way to start). -->
				<div class="views">{#if ui.mode === null}<BringIn />{:else}{@render children()}{/if}</div>
			</div>
		</main>
		<Panel />
		{#if !np}<Resizer edge="side" /><Resizer edge="queue" />{/if}
		{#if np}{#if roomFull}{#if RoomFull}{@const R = RoomFull}<R />{/if}{:else}<NowPlaying />{/if}{/if}
		{#if !np}<PlayerBar />{/if}
	</div>
	{#if ContextMenu}<ContextMenu />{/if}
	{#if ui.choices}<ChoiceMenu />{/if}
	<PickBar />
	<Toast />
	<PhoneTransfer />
	{#if ui.palette}<CommandPalette />{/if}
	{#if ui.keys}<KeysSheet />{/if}
	{#if ui.smart}<SmartEditor />{/if}
	{#if ui.deleting}<DeleteSongs />{/if}
	{#if ui.editing}<EditTags />{/if}
	{#if ui.filling}<FillTags />{/if}
	{#if ui.posting && PostDialog}<PostDialog />{/if}
	{#if ui.layout && HomeLayout}<HomeLayout />{/if}
	{#if ui.accountFlow && AccountFlow}{@const Flow = AccountFlow}<Flow />{/if}
</div>
{/if}
