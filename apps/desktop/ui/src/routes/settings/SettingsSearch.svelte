<!-- The search box at the top of Settings: finds a setting by its name, its line or the words people use for it, and goes
     straight to it (the page scrolls to the row and marks it). Arrows move, Enter goes, Escape clears, then leaves. -->
<script lang="ts">
	import { goto } from '$app/navigation';
	import Icon from '../../lib/ui/Icon.svelte';
	import { settingsCtx } from './context';
	import { CAT_NAMES, hrefOf, search, shown, type Entry } from './search-index';

	let q = $state('');
	let active = $state(0);
	let focused = $state(false);
	let box = $state<HTMLInputElement>();

	const found = $derived(search(q, shown(settingsCtx())).slice(0, 8));
	const typed = $derived(q.trim().length > 0);
	const open = $derived(focused && typed);
	$effect(() => {
		void found.length;
		if (active >= found.length) active = Math.max(0, found.length - 1);
	});

	function go(e: Entry | undefined) {
		if (!e) return;
		q = '';
		box?.blur();
		void goto(hrefOf(e));
	}
	function key(e: KeyboardEvent) {
		if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
			if (!found.length) return;
			e.preventDefault();
			active = (active + (e.key === 'ArrowDown' ? 1 : found.length - 1)) % found.length;
		} else if (e.key === 'Enter') {
			if (!found.length) return;
			e.preventDefault();
			go(found[active]);
		} else if (e.key === 'Escape') {
			e.preventDefault();
			e.stopPropagation();
			if (q) q = '';
			else box?.blur();
		}
	}
</script>

<div class="set-find">
	<div class="hd-search set-find-box">
		<Icon name="search" />
		<input
			bind:this={box}
			bind:value={q}
			type="search"
			role="combobox"
			placeholder="Search settings"
			aria-label="Search settings"
			aria-expanded={open}
			aria-controls="set-find-list"
			aria-autocomplete="list"
			aria-activedescendant={open && found.length ? `set-find-${active}` : undefined}
			autocomplete="off"
			spellcheck="false"
			onfocus={() => (focused = true)}
			onblur={() => (focused = false)}
			oninput={() => (active = 0)}
			onkeydown={key}
		/>
	</div>
	{#if open}
		<div class="set-find-pop">
			{#if found.length}
				<ul id="set-find-list" class="set-find-list" role="listbox" aria-label="Matching settings">
					{#each found as e, i (e.cat + e.target + e.label)}
						<!-- the mouse chooses on press (before the box loses focus and the list goes) -->
						<li id="set-find-{i}" role="option" aria-selected={i === active} class:on={i === active} onpointerenter={() => (active = i)} onpointerdown={(ev) => (ev.preventDefault(), go(e))}>
							<span class="set-find-n">{e.label}<i>{CAT_NAMES[e.cat]}</i></span>
							<span class="set-find-d">{e.desc}</span>
						</li>
					{/each}
				</ul>
			{:else}
				<p id="set-find-list" class="set-find-none" role="status">Nothing in Settings matches “{q.trim()}”. Try another word, like volume, theme or lyrics.</p>
			{/if}
		</div>
	{/if}
</div>
