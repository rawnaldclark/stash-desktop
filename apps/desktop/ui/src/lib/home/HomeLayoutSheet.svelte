<!-- The Home layout sheet (its own chunk; opened at the end of Home, from Settings › Appearance and the command palette): Home's sections
     in order, each with a handle to drag it and a switch to show or hide it, over the Home it changes. Kept on this computer
     (layout.svelte.ts); the Home of local files only has a list of its own. Community's switch is the one in Settings › General, which
     the core keeps. A native modal dialog: focus stays inside, Escape or a click outside closes it. -->
<script lang="ts">
	import { onMount, tick } from 'svelte';
	import { communityHome } from '../community/home.svelte';
	import Icon from '../ui/Icon.svelte';
	import { reorder } from '../ui/reorder';
	import { ui } from '../ui/state.svelte';
	import { homeLayout, localLayout, type Layout } from './layout.svelte';

	// The Home on screen: how Stash runs doesn't change under an open sheet.
	const layout = (ui.local ? localLayout : homeLayout) as unknown as Layout<string>;
	const community = !ui.local;
	if (community) void communityHome.load();
	const byKey = new Map(layout.sections.map((s) => [s.key, s] as const));
	const rows = $derived(layout.v.order.map((k) => byKey.get(k)!));
	const isOn = (k: string) => (k === 'community' ? communityHome.on !== false : !layout.v.hidden.includes(k));
	/** Said to a screen reader after a move: a list that changed without its focus moving says nothing by itself. */
	let said = $state('');

	function setOn(k: string, on: boolean) {
		if (k === 'community') void communityHome.set(on);
		else layout.show(k, on);
	}
	function move(from: number, to: number) {
		layout.move(from, to);
		said = `${rows[to]!.name}: ${to + 1} of ${rows.length}`;
	}
	const changed = $derived(!layout.isDefault || (community && !isOn('community')));
	let list = $state<HTMLElement>();
	function reset() {
		layout.reset();
		if (community && !isOn('community')) setOn('community', true);
		said = 'Home is back to how it was';
		void tick().then(() => list?.querySelector<HTMLElement>('.rd-h')?.focus()); // the button is gone
	}

	let dlg = $state<HTMLDialogElement>();
	const opener = typeof document === 'undefined' ? null : (document.activeElement as HTMLElement | null);
	onMount(() => {
		dlg?.showModal();
		return () => dlg?.close();
	});
	function backdrop(e: MouseEvent) {
		if (e.target !== dlg || !dlg) return;
		const r = dlg.getBoundingClientRect();
		if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom) dlg.close();
	}
</script>

<!-- Keys pressed in the sheet stay in it: Space on a switch must not play or pause behind it (the layout's shortcuts listen on the window).
     Not Alt+Left, which is Back there and closes it. -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog
	class="hl"
	bind:this={dlg}
	aria-labelledby="hl-h"
	aria-describedby="hl-d"
	onclick={backdrop}
	onkeydown={(e) => e.key !== 'Escape' && !e.altKey && e.stopPropagation()}
	onclose={() => {
		ui.layout = false;
		opener?.focus?.();
	}}
>
	<h2 class="hl-h" id="hl-h">Home layout</h2>
	<p class="hl-d" id="hl-d">Drag Home’s sections into the order you like, or hide the ones you don’t use. Kept on this computer.</p>
	<ul class="hl-list" bind:this={list} use:reorder={{ row: '.hl-row', handle: '.rd-h', onmove: move }}>
		{#each rows as s (s.key)}
			<li class="hl-row">
				<button type="button" class="rd-h" aria-label="Move {s.name}" title="Drag to move, or press Arrow Up or Down" aria-keyshortcuts="ArrowUp ArrowDown"><Icon name="drag_indicator" /></button>
				<span class="hl-t" class:off={!isOn(s.key)}><b>{s.name}</b>{#if s.sub}<i>{s.sub}</i>{/if}</span>
				<button type="button" class="sw" role="switch" aria-checked={isOn(s.key)} aria-label="Show {s.name} on Home" onclick={() => setOn(s.key, !isOn(s.key))}><i></i></button>
			</li>
		{/each}
	</ul>
	<p class="vh" role="status">{said}</p>
	<div class="hl-acts">
		{#if changed}<button type="button" class="btn ghost" onclick={reset}>Reset</button>{/if}
		<button type="button" class="btn hl-done" onclick={() => dlg?.close()}>Done</button>
	</div>
</dialog>

<style>
	.hl { width: min(480px, calc(100vw - 32px)); max-height: calc(100dvh - 48px); padding: 24px 24px 20px; border-radius: 20px; border: 1px solid var(--wp-line-2); background: var(--wp-field); color: var(--wp-text); box-shadow: var(--shadow-card); font: 400 14px/1.45 var(--font-body); overflow: auto; overscroll-behavior: contain; }
	.hl::backdrop { background: rgb(0 0 0 / .5); }
	.hl-h { margin: 0 0 6px; font: 700 22px/1.2 var(--font-display); letter-spacing: -.015em; }
	.hl-d { margin: 0 0 14px; color: var(--wp-text-2); max-width: 46ch; }
	.hl-list { display: grid; list-style: none; margin: 0 -8px; padding: 0; }
	.hl-row { display: flex; align-items: center; gap: 12px; min-height: 56px; padding: 6px 8px; border-radius: 12px; }
	/* always there: moving is what the sheet is for (in a song list the handle waits for the pointer) */
	.hl .rd-h { width: 32px; height: 40px; margin: 0; opacity: 1; }
	.hl-t { display: grid; gap: 1px; flex: 1; min-width: 0; }
	.hl-t b { font: 500 15px/1.3 var(--font-body); color: var(--wp-text); }
	.hl-t i { font: 400 13px/1.35 var(--font-body); color: var(--wp-text-2); }
	.hl-t.off b { color: var(--wp-text-2); }
	.hl-row:global(.rd-drag) { background: color-mix(in srgb, var(--wp-field) 88%, var(--wp-text)); }
	.hl .sw { position: relative; width: 44px; height: 26px; border-radius: 13px; flex: none; background: var(--wp-line-2); transition: background-color var(--dur-short); }
	.hl .sw i { position: absolute; left: 3px; top: 3px; width: 20px; height: 20px; border-radius: 50%; background: var(--cream); box-shadow: 0 1px 3px rgb(0 0 0 / .4); transition: transform var(--dur-short) var(--ease-out-expo); }
	.hl .sw[aria-checked='true'] { background: var(--acc); }
	.hl .sw[aria-checked='true'] i { transform: translateX(18px); }
	.hl-acts { display: flex; align-items: center; gap: 8px; margin-top: 16px; }
	.hl-done { margin-left: auto; }
	@media (forced-colors: active) { .hl .sw { border: 1px solid ButtonText; } .hl .sw i { background: ButtonText; } .hl .sw[aria-checked='true'] { background: Highlight; } }
	@media (prefers-reduced-motion: reduce) { .hl .sw i { transition: none; } }
</style>
