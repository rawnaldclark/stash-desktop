<!-- Front row (Community redrawn 2026-12-26, the owner's pick): what people are playing and posting, one at a time. Its cover stands beside the
     sentence that says who did what ("Maya made Late night drive"), on that cover's own blurred colours, and it plays right there; three more
     wait beside it, and one clicked comes to the front. Left alone it moves on by itself, slowly, until someone clicks in it; a mouse over it
     or a hidden window holds it. The rules are front-row.ts's. -->
<script lang="ts">
	import { onMount, type Snippet, tick } from 'svelte';
	import { player } from '../app';
	import { artUrl } from '../core';
	import { session } from '../sessions/session.svelte';
	import { tuneIn } from '../sessions/tune-in.svelte';
	import { personColor } from '../sessions/words';
	import Cover from '../ui/Cover.svelte';
	import Icon from '../ui/Icon.svelte';
	import { DEFAULT_PALETTE, loadPalette, type Palette } from '../ui/palette';
	import { ui } from '../ui/state.svelte';
	import { communityMessage } from './client';
	import { factsOf, FRONT_EVERY_MS, FRONT_NEXT, frontCover, frontIndex, kickerOf, litWords, nextAfter, plain, sentenceOf, type FrontItem } from './front-row';
	import { client, itemsOf, playPost, postPlay } from './live.svelte';
	import { composer } from './posting.svelte';
	import CoverGlow from './CoverGlow.svelte';
	import QuietVotes from './QuietVotes.svelte';
	import type { PostSummary } from './rules';

	/** With nothing to show it is its header alone, so what has the focus there keeps it when the first ones come in. */
	let { items, now, header }: { items: FrontItem[]; now: number; header: Snippet } = $props();

	const playerState = player.state;
	let frontId = $state<string | null>(null);
	/** Someone has clicked in it: it stays where they leave it. */
	let touched = $state(false);
	/** It has changed since it was first drawn: only then do the words light up and the rows slide. */
	let moved = $state(false);
	/** How many rows the waiting list slides up by after the last change. */
	let jump = $state(0);
	let over = $state(false);
	/** The keyboard is in it: it holds still, or what has the focus would go from under it. */
	let focused = $state(false);
	let seen = $state(false);
	let awake = $state(true);
	let still = $state(false);
	let box = $state<HTMLElement>();

	const index = $derived(frontIndex(items, frontId));
	const item = $derived<FrontItem | undefined>(items[index]);
	const next = $derived(item ? nextAfter(items, index) : []);
	const art = $derived(item ? artUrl(frontCover(item)) : undefined);
	const words = $derived(item ? litWords(sentenceOf(item)) : []);

	function toFront(at: number) {
		jump = (at - index + items.length) % items.length;
		frontId = items[at]!.id;
		moved = true;
	}
	function pick(f: FrontItem) {
		touched = true;
		toFront(frontIndex(items, f.id));
		// The row pressed is gone: the focus goes on to the sentence it became.
		void tick().then(() => box?.querySelector<HTMLElement>('.fr-say > *')?.focus({ preventScroll: true }));
	}

	onMount(() => {
		const quiet = matchMedia('(prefers-reduced-motion: reduce)');
		const motion = () => (still = quiet.matches);
		const shown = () => (awake = document.visibilityState === 'visible');
		motion();
		shown();
		quiet.addEventListener('change', motion);
		document.addEventListener('visibilitychange', shown);
		const watch = new IntersectionObserver((e) => (seen = e[0]!.isIntersecting), { threshold: 0.5 });
		if (box) watch.observe(box);
		return () => {
			quiet.removeEventListener('change', motion);
			document.removeEventListener('visibilitychange', shown);
			watch.disconnect();
		};
	});
	$effect(() => {
		void item?.id;
		if (items.length < 2 || touched || over || focused || !seen || !awake || still) return;
		const t = setTimeout(() => toFront((index + 1) % items.length), FRONT_EVERY_MS);
		return () => clearTimeout(t);
	});

	// ---- the cover's colours
	let palette = $state<Palette>(DEFAULT_PALETTE);
	$effect(() => {
		let gone = false;
		void loadPalette(art).then((p) => {
			if (!gone) palette = p ?? DEFAULT_PALETTE;
		});
		return () => (gone = true);
	});
	/** The next ones' covers and colours ahead, so the next one comes up whole. */
	$effect(() => {
		for (const f of next) void loadPalette(artUrl(frontCover(f)));
	});

	// ---- playing it
	let starting = $state<string | null>(null);
	const onIt = $derived(item?.kind === 'post' && postPlay.of($playerState.current?.qid) === item.post.id);
	const playing = $derived(onIt && $playerState.playing);

	/** The post opened (the feed carries no songs), or null after saying why. */
	async function opened(post: PostSummary) {
		try {
			return await client.post(post.id);
		} catch (e) {
			ui.toast(communityMessage(e));
			return null;
		}
	}
	async function play(post: PostSummary) {
		touched = true;
		if (onIt) return player.toggle();
		if (starting) return;
		starting = post.id;
		try {
			const full = await opened(post);
			if (full && !(await playPost(full))) ui.toast('Couldn’t play that. Try again.');
		} finally {
			starting = null;
		}
	}
	async function queue(post: PostSummary) {
		touched = true;
		const full = await opened(post);
		if (!full) return;
		player.enqueue(itemsOf(full), { next: true });
		ui.toast(`Added ${post.title} to Up next`);
	}
	function listen(id: string) {
		touched = true;
		void tuneIn.start(id);
	}
	const inIt = $derived(item?.kind === 'live' && session.inSession && session.station?.id === item.station.id);
</script>

{#snippet cover(f: FrontItem, min: number)}
	{@const url = artUrl(frontCover(f))}
	{#if url}<Cover artwork={[{ url }]} seed={f.kind === 'post' ? f.post.title : f.station.name} {min} eager={min > 200} />{:else if f.kind === 'live'}<span class="cv fr-own" style:--own={personColor(f.station.id)}></span>{:else}<Cover seed={f.post.title} />{/if}
{/snippet}

<!-- svelte-ignore a11y_no_static_element_interactions (the pointer only holds it still) -->
<div class="fr" bind:this={box} style:--acc={palette.vib} style:--acc-ink={palette.ink} onpointerenter={() => (over = true)} onpointerleave={() => (over = false)}>
	{@render header()}
	{#if item}
		<!-- svelte-ignore a11y_no_static_element_interactions (the focus inside only holds it still) -->
		<div class="fr-in" onfocusin={() => (focused = true)} onfocusout={() => (focused = false)}>
			{#snippet picture()}{#key item.id}<span class="fr-c" class:in={moved}>{@render cover(item, 400)}</span>{/key}{/snippet}
			{#if item.kind === 'post'}<a class="fr-cov" href="/community/{item.post.id}" tabindex="-1" aria-hidden="true" onclick={() => (touched = true)}>{@render picture()}</a>
			{:else}{@const id = item.station.id}<button type="button" class="fr-cov" tabindex="-1" aria-hidden="true" onclick={() => listen(id)}>{@render picture()}</button>{/if}
			{#key item.id}
				<div class="fr-tx" class:in={moved && !still}>
					<p class="fr-k">{#if item.kind === 'live'}<i class="fr-dot"></i>{/if}{kickerOf(item, now)}</p>
					{#snippet said()}{#each words as w, i (i)}<span class="w" class:b={w.strong} style:--at="{w.at}ms">{w.text}</span>{/each}{/snippet}
					<h3 class="fr-say">
						{#if item.kind === 'post'}<a href="/community/{item.post.id}" aria-label={plain(sentenceOf(item))} onclick={() => (touched = true)}>{@render said()}</a>
						{:else}{@const id = item.station.id}<button type="button" aria-label="Tune in. {plain(sentenceOf(item))}" onclick={() => listen(id)}>{@render said()}</button>{/if}
					</h3>
					<p class="fr-f">{factsOf(item)}</p>
					<div class="fr-go">
						{#if item.kind === 'post'}
							{@const post = item.post}
							<button type="button" class="act-play" aria-label="{playing ? 'Pause' : 'Play'} {post.title}" aria-busy={starting === post.id} onclick={() => void play(post)}><Icon name={playing ? 'pause' : 'play_arrow'} /></button>
							<button type="button" class="act-ib" aria-label="Add {post.title} to Up next" title="Add to Up next" onclick={() => void queue(post)}><Icon name="queue_play_next" /></button>
							<QuietVotes {post} />
						{:else}
							{@const id = item.station.id}
							<button type="button" class="btn fr-tune" disabled={inIt} onclick={() => listen(id)}><Icon name="sensors" />{inIt ? 'Listening' : 'Tune in'}</button>
						{/if}
					</div>
				</div>
			{/key}
			<div class="fr-nx">
				<!-- The new ones come up from under the edge, never across "Post something" below them. -->
				<div class="fr-ls-w">{#key item.id}
					<div class="fr-ls" class:up={moved && !still} style:--jump={jump}>
						{#each next as f (f.id)}
							<button type="button" class="nx" aria-label="Bring to the front: {plain(sentenceOf(f))}" onclick={() => pick(f)}>
								<span class="nx-a">{@render cover(f, 60)}</span>
								<span class="nx-t"><span>{#if f.kind === 'live'}<i class="fr-dot"></i>{/if}{#each sentenceOf(f) as p, i (i)}{#if p.strong}<b>{p.text}</b>{:else}{p.text}{/if}{/each}</span><small>{factsOf(f)}</small></span>
							</button>
						{/each}
					</div>
				{/key}</div>
				{#if next.length < FRONT_NEXT}
					<button type="button" class="nx" aria-haspopup="dialog" onclick={() => ((touched = true), composer.pick())}>
						<span class="nx-a nx-add"><Icon name="add" /></span>
						<span class="nx-t"><span><b>Post something</b></span><small>A song or one of your playlists</small></span>
					</button>
				{/if}
			</div>
		</div>
		<CoverGlow url={art} tint={item.kind === 'live' ? personColor(item.station.id) : undefined} />
	{/if}
</div>

<style>
	.fr { position: relative; isolation: isolate; container-type: inline-size; }
	/* The row is as tall as its tallest sentence (three lines), so nothing under it moves when the next one comes up. */
	.fr-in { display: grid; grid-template-columns: 248px minmax(0, 1fr) 312px; grid-template-rows: minmax(276px, auto); gap: 34px; align-items: center; padding: 6px 0 26px; }
	.fr-cov { position: relative; display: block; width: 248px; height: 248px; }
	.fr-c { position: absolute; inset: 0; display: block; border-radius: 12px; overflow: clip; box-shadow: 0 18px 44px rgb(0 0 0 / .42); }
	.fr-c :global(.cv) { display: block; width: 100%; height: 100%; object-fit: cover; }
	.fr-own { background: var(--own); }
	.fr-tx { min-width: 0; }
	.fr-k { display: flex; align-items: center; margin: 0; font: 600 13px/1.4 var(--font-body); color: var(--wp-text); }
	.fr-dot { display: inline-block; flex: none; width: 8px; height: 8px; margin-right: 7px; border-radius: 50%; background: var(--red, #ff4d5e); }
	.fr-say { margin: 8px 0 8px; font: 700 clamp(28px, 3.7cqi, 42px)/1.12 var(--font-display); letter-spacing: -.025em; text-wrap: balance; color: var(--wp-text); overflow-wrap: anywhere; }
	.fr-say a, .fr-say button { display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 3; line-clamp: 3; overflow: hidden; padding-bottom: .1em; font: inherit; letter-spacing: inherit; text-align: left; color: inherit; }
	.w { white-space: pre-wrap; opacity: .82; }
	.w.b { opacity: 1; }
	/* On the cover's colours: a step up from the pages' second colour, so it reads over a white one too. */
	.fr-f { margin: 0; font: 400 15px/1.45 var(--font-body); color: color-mix(in srgb, var(--wp-text) 80%, transparent); }
	.fr-go :global(.qv-n) { color: color-mix(in srgb, var(--wp-text) 80%, transparent); }
	.fr-go { display: flex; align-items: center; gap: 12px; margin-top: 20px; }
	.fr-go :global(.act-play) { transition: background-color 900ms, transform var(--dur-short) var(--ease-out-expo); }
	.fr-go :global(.act-play[aria-busy='true']) { cursor: progress; opacity: .7; }
	.fr-tune { background: var(--acc); color: var(--acc-ink); }
	.fr-nx { min-width: 0; }
	.fr-ls-w { overflow: hidden; }
	.nx { display: flex; align-items: center; gap: 13px; width: 100%; height: 66px; padding: 0 12px; border-radius: 12px; text-align: left; font: 400 14.5px/1.35 var(--font-body); color: var(--wp-text-2); transition: background-color 200ms; }
	@media (hover: hover) and (pointer: fine) { .nx:hover { background: color-mix(in srgb, var(--wp-text) 7%, transparent); } }
	.nx-a { flex: none; display: block; width: 48px; height: 48px; border-radius: 8px; overflow: clip; }
	.nx-a :global(.cv) { display: block; width: 100%; height: 100%; object-fit: cover; }
	.nx-add { display: grid; place-items: center; color: var(--wp-text); background: color-mix(in srgb, var(--wp-text) 9%, transparent); }
	.nx-t { flex: 1; min-width: 0; display: grid; gap: 2px; }
	.nx-t > span, .nx-t small { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
	.nx-t b { font-weight: 600; color: var(--wp-text); }
	.nx-t small { font-size: 12.5px; }
	/* Narrower: the next ones go under it, side by side. */
	@container (max-width: 940px) {
		.fr-in { grid-template-columns: 200px minmax(0, 1fr); grid-template-rows: minmax(252px, auto) auto; gap: 20px 28px; }
		.fr-cov { width: 200px; height: 200px; }
		.fr-nx { grid-area: 2 / 1 / auto / -1; margin: 0 -12px; }
	}
	@container (max-width: 560px) {
		.fr-in { grid-template-columns: 132px minmax(0, 1fr); grid-template-rows: minmax(228px, auto) auto; gap: 14px 18px; }
		.fr-cov { width: 132px; height: 132px; }
	}
	@media (prefers-reduced-motion: no-preference) {
		.fr-c.in { animation: fr-come 1.2s ease both; }
		.fr-tx.in .fr-k, .fr-tx.in .fr-f, .fr-tx.in .fr-go { animation: fr-come 420ms ease 200ms both; }
		.fr-tx.in .w { animation: fr-word 700ms cubic-bezier(.2, .7, .3, 1) var(--at) both; }
		.fr-ls.up { animation: fr-up 900ms cubic-bezier(.3, .75, .2, 1) both; }
	}
	@keyframes fr-come { from { opacity: 0; } }
	@keyframes fr-word { from { opacity: 0; } }
	@keyframes fr-up { from { transform: translateY(calc(var(--jump) * 66px)); } }
</style>
