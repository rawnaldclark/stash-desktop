<!-- A post's vote: up, the score, down. The arrows are dimmed until 30 s of the post has been heard here (Android and the web the same);
     a tap on a dimmed one says why. Your own post can't be voted on, so it shows the score only. -->
<script lang="ts">
	import Icon from '../ui/Icon.svelte';
	import { votePill } from './chart';
	import type { PostSummary } from './rules';
	import { tapVote } from './voting.svelte';

	let { post, big = false }: { post: Pick<PostSummary, 'id' | 'title' | 'up' | 'down' | 'myVote' | 'mine' | 'heard'>; big?: boolean } = $props();
	const v = $derived(votePill(post));
</script>

<span class="vc" class:big role="group" aria-label="Votes for {post.title}">
	{#if v.enabled}
		<button type="button" class="vc-b" class:on={v.upLit} class:dim={v.upDimmed} aria-pressed={v.upLit} aria-label="Vote {post.title} up" title={v.listenFirst ? 'Play it for 30 seconds to vote' : 'Vote up'} onclick={() => tapVote(post.id, 1)}><Icon name="arrow_upward" /></button>
	{/if}
	<span class="vc-n" class:on={v.upLit || v.downLit} aria-label="Score {v.score}">{v.score}</span>
	{#if v.enabled}
		<button type="button" class="vc-b" class:on={v.downLit} data-v="-1" class:dim={v.downDimmed} aria-pressed={v.downLit} aria-label="Vote {post.title} down" title={v.listenFirst ? 'Play it for 30 seconds to vote' : 'Vote down'} onclick={() => tapVote(post.id, -1)}><Icon name="arrow_downward" /></button>
	{/if}
</span>

<style>
	.vc { display: inline-flex; align-items: center; flex: none; height: 28px; border-radius: 999px; color: var(--wp-text-2); }
	.vc.big { height: 40px; padding: 0 6px; border: 1px solid var(--wp-line-2); }
	.vc-b { display: grid; place-items: center; width: 26px; height: 26px; border-radius: 50%; color: var(--wp-text-2); transition: color var(--dur-short), background-color var(--dur-short); }
	.big .vc-b { width: 32px; height: 32px; }
	.vc-b :global(.ic) { width: 18px; height: 18px; }
	.big .vc-b :global(.ic) { width: 20px; height: 20px; }
	@media (hover: hover) and (pointer: fine) { .vc-b:hover { background: var(--wp-hover); color: var(--wp-text); } }
	.vc-b.on { color: var(--acc-text); }
	.vc-b.on[data-v='-1'] { color: #9aa0ff; }
	.vc-b.dim { opacity: .38; }
	.vc-n { min-width: 2.2ch; text-align: center; font: 600 13px/1 var(--font-body); font-variant-numeric: tabular-nums; color: var(--wp-text); }
	.big .vc-n { font-size: 15px; min-width: 2.6ch; }
	.vc-n.on { color: var(--acc-text); }
</style>
