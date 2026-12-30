<!-- A menu of choices (a playlist's, a folder's, the sidebar's "new"): the song menu's look and keys (arrow keys, Home,
     End, Escape; focus goes back where it was). An entry can ask for a name in place (a new folder, a folder's new name). -->
<script lang="ts">
	import { focusNow } from './focus';
	import { tick } from 'svelte';
	import Icon from './Icon.svelte';
	import { Settle } from './settle.svelte';
	import { ui, type Choice } from './state.svelte';

	let el = $state<HTMLElement>();
	let pos = $state({ x: 0, y: 0 });
	/** The entry asking for a name, by its place; and the name so far. */
	let asking = $state<number | null>(null);
	let name = $state('');

	const c = $derived(ui.choices);
	/** A question: not answered by the click that opened it, or by that click's second half. */
	const settle = new Settle();
	const first = () => el?.querySelector<HTMLElement>('[role^="menuitem"]')?.focus();

	$effect(() => {
		if (!c) return;
		if (c.asks) settle.begin();
		asking = null;
		name = '';
		pos = { x: c.x, y: c.y };
		const up = !!c.up;
		tick().then(() => {
			if (!el) return;
			const r = el.getBoundingClientRect();
			pos = {
				x: Math.max(8, Math.min(pos.x, window.innerWidth - r.width - 8)),
				y: Math.max(8, Math.min(up ? pos.y - r.height : pos.y, window.innerHeight - r.height - 8))
			};
			first();
		});
		return () => settle.end();
	});
	// Asking for a name makes the menu taller: it stays inside the window.
	$effect(() => {
		void asking;
		tick().then(() => {
			if (!el) return;
			const h = el.getBoundingClientRect().height;
			if (pos.y + h > window.innerHeight - 8) pos = { ...pos, y: Math.max(8, window.innerHeight - h - 8) };
		});
	});

	function close(refocus = true) {
		const a = c?.anchor;
		ui.choices = null;
		if (refocus && a?.isConnected) a.focus();
	}
	/** Runs a choice once the menu is gone (a choice may open another menu, or a page). */
	function choose(run: () => void) {
		close();
		run();
	}
	function press(e: MouseEvent, i: number, choice: Choice) {
		if (c?.asks && !settle.answers(e)) return;
		if (choice.ask) ask(i, choice);
		else choose(choice.run ?? (() => {}));
	}
	function ask(i: number, choice: Choice) {
		asking = i;
		name = choice.ask?.value ?? '';
	}
	function named(choice: Choice) {
		const make = choice.ask?.make;
		const text = name.trim();
		if (make && text) choose(() => make(text));
	}

	function onkey(e: KeyboardEvent) {
		if (e.key === 'Escape') {
			e.preventDefault();
			e.stopPropagation();
			if (asking !== null) {
				asking = null;
				tick().then(first);
			} else close();
			return;
		}
		if (asking !== null) return;
		const items = [...(el?.querySelectorAll<HTMLElement>('[role^="menuitem"]') ?? [])];
		const i = items.indexOf(document.activeElement as HTMLElement);
		if (e.key === 'ArrowDown') {
			e.preventDefault();
			items[(i + 1) % items.length]?.focus();
		} else if (e.key === 'ArrowUp') {
			e.preventDefault();
			items[(i - 1 + items.length) % items.length]?.focus();
		} else if (e.key === 'Home') {
			e.preventDefault();
			items[0]?.focus();
		} else if (e.key === 'End') {
			e.preventDefault();
			items[items.length - 1]?.focus();
		} else if (e.key === 'Tab') close(false);
	}
</script>

<!-- a press outside closes it; a mouse's Back and Forward buttons (3 and 4) are for ui/back.ts -->
<svelte:window onpointerdown={(e) => { if (e.button < 3 && c && settle.ready && el && !el.contains(e.target as Node)) close(false); }} onresize={() => c && close(false)} />

{#if c}
	<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
	<div class="menu" role="menu" aria-label={c.label} aria-describedby={c.note ? 'choices-note' : undefined} tabindex="-1" bind:this={el} style="left:{pos.x}px;top:{pos.y}px" onkeydown={onkey}>
		{#if c.title}<p class="mh">{c.title}</p>{/if}
		{#if c.note}<p class="mn" id="choices-note" aria-live="polite">{c.note}</p>{/if}
		{#each c.choices as choice, i (i)}
			{#if choice.head}<p class="mh" class:mh-sep={i > 0}>{choice.head}</p>{/if}
			{#if asking === i && choice.ask}
				<form class="mnew" onsubmit={(e) => { e.preventDefault(); named(choice); }}>
					<input aria-label={choice.ask.placeholder} placeholder={choice.ask.placeholder} bind:value={name} use:focusNow maxlength="80" />
					<button type="submit" disabled={!name.trim()}>{choice.ask.submit}</button>
				</form>
			{:else if choice.checked !== undefined}
				<button type="button" role="menuitemradio" aria-checked={choice.checked} class="mi" class:mi-on={choice.checked} onclick={(e) => press(e, i, choice)}><Icon name={choice.checked ? 'check' : choice.icon} /><span>{choice.label}</span></button>
			{:else}
				<button type="button" role="menuitem" class="mi" class:mi-danger={choice.danger} class:mi-new={!settle.ready} aria-disabled={settle.ready ? undefined : 'true'} onclick={(e) => press(e, i, choice)}><Icon name={choice.icon} /><span>{choice.label}</span></button>
			{/if}
		{/each}
	</div>
{/if}
