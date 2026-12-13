<!-- A Community post as a card (Card.svelte's box and look): its picture, its title, "Mix · 34 songs", and who posted it with its vote.
     A song card plays at once (its 30 s start the post's heard count, which wakes its vote); a playlist or mix card opens its page. -->
<script lang="ts">
	import { communityMessage } from './client';
	import { posterLine, postFacts } from './chart';
	import PostCover from './PostCover.svelte';
	import type { PostSummary } from './rules';
	import { client, playPost } from './live.svelte';
	import { ui } from '../ui/state.svelte';
	import VoteControl from './VoteControl.svelte';

	let { post, now }: { post: PostSummary; now: number } = $props();

	let busy = $state(false);
	/** A song post: its song is fetched (the feed holds no songs) and played from the post. */
	async function play() {
		if (busy) return;
		busy = true;
		try {
			const full = await client.post(post.id);
			if (!(await playPost(full))) ui.toast('Couldn’t play that. Try again.');
		} catch (e) {
			ui.toast(communityMessage(e));
		} finally {
			busy = false;
		}
	}
	const by = $derived(post.mine ? ['You', posterLine(post, now)].join(' · ') : posterLine(post, now));
</script>

<div class="card card-m cm-card">
	<PostCover {post} />
	<b title={post.title}>{post.title}</b>
	<i>{postFacts(post)}</i>
	<span class="cm-foot">
		<i class="cm-by" title={by}>{by}</i>
		<VoteControl {post} />
	</span>
	{#if post.kind === 'song'}
		<button type="button" class="card-hit" aria-label="Play {post.title}{post.artist ? ` by ${post.artist}` : ''}" aria-busy={busy} onclick={play}></button>
	{:else}
		<a class="card-hit" href="/community/{post.id}" aria-label="{post.title}, {postFacts(post)}"></a>
	{/if}
</div>

<style>
	.cm-foot { position: relative; z-index: 2; display: flex; align-items: center; justify-content: space-between; gap: 4px; min-width: 0; margin-top: 2px; }
	.cm-by { min-width: 0; flex: 1; }
	.cm-card :global(.card-hit[aria-busy='true']) { cursor: progress; }
</style>
