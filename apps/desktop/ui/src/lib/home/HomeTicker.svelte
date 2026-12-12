<!-- Home's ticker tape (the web player's SupporterTicker, the phone's TickerTape.kt): announcements and the early donors' words as one
     strip. Two copies of the tape slide left by one tape width (a transform only), at about 31 px a second; paused off-screen, on
     hover or focus, and for reduced motion (then the whole list wraps, still). The moving strip is hidden from screen readers; a plain
     list carries the same words. The strip is a button that opens the support page (Ko-fi) through the core, whose shell opens only that
     one page besides Last.fm's. The live supporters come through the core (never when offline); any failure leaves the early ones. -->
<script lang="ts">
	import { onMount } from 'svelte';
	import { offline } from '../app';
	import * as core from '../core';
	import { SUPPORT_URL, loadTicker, passSeconds, resolveAnnouncements, tickerSegments, withLegacy, type RemoteTicker, type Supporter } from './ticker';

	let live = $state.raw<Supporter[]>([]);
	// The tip jar's announcements and cadence (null = none sent: the built-in lines stay).
	let remote = $state.raw<Pick<RemoteTicker, 'announcements' | 'every'> | null>(null);
	const segs = $derived.by(() => {
		const lines = resolveAnnouncements(remote);
		return tickerSegments(withLegacy(live), lines.texts, lines.every);
	});
	let root = $state<HTMLElement>();
	let tape = $state<HTMLElement>();
	let seconds = $state(60);
	let visible = $state(false);

	onMount(() => {
		const io = new IntersectionObserver((e) => (visible = e.some((x) => x.isIntersecting)));
		if (root) io.observe(root);
		return () => io.disconnect();
	});

	// The live supporters, asked once Stash is online (the core keeps the answer ten minutes); a failure leaves the early ones.
	$effect(() => {
		if ($offline) return;
		let current = true;
		loadTicker(core.supporters).then((answer) => {
			if (!current || !answer) return;
			live = answer.supporters;
			remote = answer;
		});
		return () => (current = false);
	});

	// One pass = one tape width, measured once the words are in (and again when the live supporters change it).
	$effect(() => {
		void segs;
		if (!tape) return;
		const w = tape.getBoundingClientRect().width;
		if (w > 0) seconds = passSeconds(w);
	});

	/** The click: the core's shell opens the support page; in a browser (no shell) the page does, only that one page. */
	async function support() {
		try {
			const said = await core.openSupport();
			if (said.url === SUPPORT_URL) window.open(said.url, '_blank', 'noopener');
		} catch {
			/* nothing to say: the tape is only a shortcut */
		}
	}
</script>

{#snippet line()}
	{#each segs as s, i (i)}
		{#if s.kind === 'shout'}
			<span class="tk-seg"><b>{s.name} · {s.amount}</b>{#if s.message}<i>“{s.message}”</i>{/if}</span>
		{:else}
			<span class="tk-seg tk-note">{s.text}</span>
		{/if}
	{/each}
{/snippet}

<div class="tk" class:run={visible} bind:this={root}>
	<button type="button" class="tk-strip" aria-label="Support Stash on Ko-fi" title="Support Stash on Ko-fi" onclick={support}>
		<span class="tk-run" style="--tk-dur:{seconds}s" aria-hidden="true">
			<span class="tk-tape" bind:this={tape}>{@render line()}</span>
			<span class="tk-tape tk-copy">{@render line()}</span>
		</span>
	</button>
	<ul class="vh" aria-label="Announcements and supporters">
		{#each segs as s, i (i)}
			<li>{s.kind === 'shout' ? `${s.name}, ${s.amount}${s.message ? `: “${s.message}”` : ''}` : s.text}</li>
		{/each}
	</ul>
</div>

<style>
	.tk { min-height: 40px; margin-bottom: 20px; border-radius: 12px; background: var(--wp-side); border: 1px solid var(--wp-line); overflow: clip; contain: layout paint; }
	.tk-strip { display: block; width: 100%; padding: 10px 0; overflow: clip; background: none; border: 0; border-radius: inherit; color: inherit; text-align: left; font: inherit; cursor: pointer; }
	.tk-strip:focus-visible { outline: 2px solid var(--wp-text); outline-offset: -2px; }
	.tk.run .tk-strip:focus-visible .tk-run { animation-play-state: paused; }
	.tk-run { display: flex; width: max-content; will-change: transform; animation: tk-slide var(--tk-dur, 60s) linear infinite; animation-play-state: paused; }
	.tk.run .tk-run { animation-play-state: running; }
	.tk.run .tk-strip:hover .tk-run { animation-play-state: paused; }
	.tk-tape { display: flex; flex: none; white-space: nowrap; padding-left: 16px; font: 500 13px/20px var(--font-body); }
	/* every entry ends with a quiet dot, the last one too: it is the beat between two passes of the tape */
	.tk-seg { position: relative; display: inline-flex; gap: 8px; padding: 0 36px 0 0; }
	.tk-seg::after { content: '·'; position: absolute; right: 15px; color: var(--wp-text-2); opacity: .5; }
	.tk-seg b { font-weight: 600; color: var(--wp-text); }
	.tk-seg i { color: var(--wp-text-2); font-style: italic; }
	.tk-note { color: var(--wp-text-2); }
	@keyframes tk-slide { to { transform: translateX(-50%); } }
	@media (prefers-reduced-motion: reduce) {
		.tk-run { animation: none; width: auto; will-change: auto; }
		.tk-tape { flex: 1 1 auto; min-width: 0; flex-wrap: wrap; white-space: normal; row-gap: 6px; padding: 0 12px; }
		.tk-copy { display: none; }
		.tk-seg { flex-wrap: wrap; max-width: 100%; padding-right: 20px; }
		.tk-seg::after { display: none; }
	}
</style>
