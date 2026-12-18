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

	let { post, now, own = false }: { post: PostSummary; now: number; /** On Your posts: says how long it stays up and if votes hid it, and a song's card opens its page too (to take it down) */ own?: boolean } = $props();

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
	const by = $derived(own ? posterLine(post, now, true) : post.mine ? ['You', posterLine(post, now)].join(' · ') : posterLine(post, now));
</script>

<div class="card card-m cm-card">
	<PostCover {post} />
	<b title={post.title}>{post.title}</b>
	<i>{postFacts(post)}</i>
	<i class="cm-by" title={by}>{by}</i>
	{#if own && post.hidden}<i>Hidden by votes</i>{/if}
	<span class="cm-vote"><VoteControl {post} /></span>
	{#if post.kind === 'song' && !own}
		<button type="button" class="card-hit" aria-label="Play {post.title}{post.artist ? ` by ${post.artist}` : ''}" aria-busy={busy} onclick={play}></button>
	{:else}
		<a class="card-hit" href="/community/{post.id}" aria-label="{post.title}, {postFacts(post)}"></a>
	{/if}
</div>

<style>
	/* the vote sits under the poster's line, its arrow lined up with the text above; it lies over the card's link */
	.cm-vote { position: relative; z-index: 2; justify-self: start; margin: 2px 0 -2px -4px; }
	.cm-card :global(.card-hit[aria-busy='true']) { cursor: progress; }
</style>
