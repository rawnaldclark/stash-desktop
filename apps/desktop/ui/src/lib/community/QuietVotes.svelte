<!-- A post's votes in Front row and the lists under it: only their number until 30 s of the post have been heard here, with a line under it
     that fills while it plays; then the arrows (VoteControl). Your own post keeps the number. A tap on the number says what it waits for. -->
<script lang="ts">
	import { HEARD_AFTER_MS } from './listen';
	import { postPlay } from './live.svelte';
	import type { PostSummary } from './rules';
	import VoteControl from './VoteControl.svelte';
	import { tapVote } from './voting.svelte';

	let { post }: { post: PostSummary } = $props();
	// A vote from before the listening rule stays yours to take back.
	const awake = $derived(!post.mine && (post.heard || !!post.myVote));
	const score = $derived(post.up - post.down);
	const count = $derived(`${score} ${score === 1 ? 'vote' : 'votes'}`);
	const heard = $derived(Math.min(1, (postPlay.heardMs[post.id] ?? 0) / HEARD_AFTER_MS));
</script>

{#if awake}
	<span class="qv qv-in"><VoteControl {post} /></span>
{:else if post.mine}
	<span class="qv qv-n">{count}</span>
{:else}
	<button type="button" class="qv qv-n" title="Play it for 30 seconds to vote" aria-label="{post.title}: {count}. Play it for 30 seconds to vote" onclick={() => tapVote(post.id, 1)}>
		{count}<i style:transform="scaleX({heard})" class:on={heard > 0}></i>
	</button>
{/if}

<style>
	.qv { position: relative; flex: none; white-space: nowrap; }
	.qv-n { padding: 8px 0 6px; font: 600 13px/1.3 var(--font-body); font-variant-numeric: tabular-nums; color: var(--wp-text-2); }
	.qv-n i { position: absolute; left: 0; right: 0; bottom: 2px; height: 2px; border-radius: 1px; background: var(--acc, var(--wp-text)); transform-origin: 0 0; opacity: 0; transition: transform 500ms linear, opacity 300ms; }
	.qv-n i.on { opacity: 1; }
	@media (prefers-reduced-motion: no-preference) {
		.qv-in { animation: qv-in 500ms var(--ease-standard) both; }
	}
	@keyframes qv-in { from { opacity: 0; } }
</style>
