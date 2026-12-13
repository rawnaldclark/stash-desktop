<!-- Settings › About: what Home's ticker used to say, as plain still lines. "From Stash" is the announcements (the tip jar's when it
     sends them, the built-in two otherwise); "Supporters" is the early donors' and Ko-fi supporters' words, with the one button that
     opens the support page through the core. The live answer is asked only while Stash is online (the core keeps it ten minutes);
     any failure leaves the built-in lines and the early supporters. Nothing here moves. -->
<script lang="ts">
	import { offline } from '../../lib/app';
	import * as core from '../../lib/core';
	import { ui } from '../../lib/ui/state.svelte';
	import { SUPPORT_URL, loadTicker, resolveAnnouncements, withLegacy, type RemoteTicker, type Supporter } from '../../lib/home/ticker';

	/** How many supporters are listed before "and N more": the tip jar can send up to 500. */
	const SHOWN = 12;

	let live = $state.raw<Supporter[]>([]);
	// The tip jar's announcements (null = none sent: the built-in lines stay).
	let remote = $state.raw<Pick<RemoteTicker, 'announcements' | 'every'> | null>(null);
	const notes = $derived(resolveAnnouncements(remote).texts);
	const all = $derived(withLegacy(live));
	const listed = $derived(all.slice(0, SHOWN));

	$effect(() => {
		if ($offline || ui.local) return;
		let current = true;
		loadTicker(core.supporters).then((answer) => {
			if (!current || !answer) return;
			live = answer.supporters;
			remote = answer;
		});
		return () => (current = false);
	});

	/** The core's shell opens the support page; in a browser (no shell) the page does, only that one page. */
	async function support() {
		try {
			const said = await core.openSupport();
			if (said.url === SUPPORT_URL) window.open(said.url, '_blank', 'noopener');
		} catch {
			/* nothing to say: the button is only a shortcut */
		}
	}
</script>

<!-- The section stays in the page even with no announcements (the tip jar sent an empty list), so the search jump to it never lands on nothing. -->
<section class="set-part" id="from-stash" aria-labelledby={notes.length ? 'h-from-stash' : undefined}>
	{#if notes.length}
		<h3 class="set-h" id="h-from-stash">From Stash</h3>
		<div class="set-card">
			<ul class="fs-list" aria-labelledby="h-from-stash">
				{#each notes as text, i (i)}
					<li class="set-sub">{text}</li>
				{/each}
			</ul>
		</div>
	{/if}
</section>

<section class="set-part" id="supporters" aria-labelledby="h-supporters">
	<h3 class="set-h" id="h-supporters">Supporters</h3>
	<div class="set-card">
		<div class="set-row">
			<span class="set-sub">Stash is free. Supporters keep it going.</span>
			<button type="button" class="btn" onclick={support}>Support Stash on Ko-fi</button>
		</div>
		<ul class="fs-list" aria-labelledby="h-supporters">
			{#each listed as s, i (i)}
				<li><span class="set-name">{s.name} · ${s.amountUsd}</span>{#if s.message}<span class="set-sub">“{s.message}”</span>{/if}</li>
			{/each}
			{#if all.length > listed.length}<li class="set-sub">and {all.length - listed.length} more</li>{/if}
		</ul>
	</div>
</section>

<style>
	.fs-list { display: grid; margin: 0; padding: 0; list-style: none; }
	.fs-list > li { display: grid; gap: 2px; padding: 12px 20px; }
	.fs-list > li + li { border-top: 1px solid var(--wp-line); }
	.fs-list > li > span { max-width: 56ch; }
</style>
