<!-- One post as a sentence, on the Community page: its cover, which plays it right there, "Maya made Late night drive" (opens the post), what it is
     and when it went up, and its votes. On Yours (`own`) also how long it has left, and whether votes have hidden it. -->
<script lang="ts">
	import { player } from '../app';
	import { artUrl } from '../core';
	import Cover from '../ui/Cover.svelte';
	import Icon from '../ui/Icon.svelte';
	import { ui } from '../ui/state.svelte';
	import { coverUrls, postFacts, posterLine } from './chart';
	import { communityMessage } from './client';
	import { plain, postSentence } from './front-row';
	import { client, playPost, postPlay } from './live.svelte';
	import QuietVotes from './QuietVotes.svelte';
	import type { PostSummary } from './rules';

	let { post, now, own = false }: { post: PostSummary; now: number; own?: boolean } = $props();

	const playerState = player.state;
	const said = $derived(postSentence(post));
	const url = $derived(artUrl(coverUrls(post)[0]));
	const onIt = $derived(postPlay.of($playerState.current?.qid) === post.id);
	const playing = $derived(onIt && $playerState.playing);
	const facts = $derived([post.kind === 'song' ? post.artist : postFacts(post), posterLine({ ...post, name: '' }, now, own)].filter((s): s is string => !!s?.trim()).join(' · '));

	let busy = $state(false);
	/** Its songs are fetched (the feed holds none) and played from the post; on the one playing it pauses, then goes on. */
	async function play() {
		if (onIt) return player.toggle();
		if (busy) return;
		busy = true;
		try {
			if (!(await playPost(await client.post(post.id)))) ui.toast('Couldn’t play that. Try again.');
		} catch (e) {
			ui.toast(communityMessage(e));
		} finally {
			busy = false;
		}
	}
</script>

<div class="pr">
	<button type="button" class="pr-a" class:on={onIt} aria-label="{playing ? 'Pause' : 'Play'} {post.title}" aria-busy={busy} onclick={() => void play()}>
		{#if url}<Cover artwork={[{ url }]} seed={post.title} min={60} />{:else}<Cover seed={post.title} />{/if}
		<span class="pr-p"><Icon name={playing ? 'pause' : 'play_arrow'} /></span>
	</button>
	<a class="pr-t" href="/community/{post.id}" title={plain(said)}>
		<span>{#each said as p, i (i)}{#if p.strong}<b>{p.text}</b>{:else}{p.text}{/if}{/each}</span>
		<small>{facts}</small>
		{#if own && post.hidden}<small class="pr-h">Hidden by votes</small>{/if}
	</a>
	<QuietVotes {post} />
</div>

<style>
	.pr { display: flex; align-items: center; gap: 14px; min-height: 78px; padding: 8px 12px; border-radius: 12px; transition: background-color 200ms; }
	@media (hover: hover) and (pointer: fine) { .pr:hover { background: var(--wp-hover); } }
	.pr-a { position: relative; flex: none; width: 58px; height: 58px; border-radius: 8px; overflow: clip; }
	.pr-a :global(.cv) { display: block; width: 100%; height: 100%; object-fit: cover; }
	.pr-a[aria-busy='true'] { cursor: progress; }
	.pr-p { position: absolute; right: 4px; bottom: 4px; display: grid; place-items: center; width: 24px; height: 24px; border-radius: 50%; color: #fff; background: rgb(0 0 0 / .62); }
	.pr-p :global(.ic) { width: 17px; height: 17px; }
	.pr-t { flex: 1; min-width: 0; display: grid; gap: 2px; font: 400 15px/1.35 var(--font-body); color: var(--wp-text-2); }
	.pr-t > span { display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; line-clamp: 2; overflow: hidden; overflow-wrap: anywhere; }
	.pr-t b { font-weight: 600; color: var(--wp-text); }
	.pr-t small { font-size: 12.5px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
	.pr-t .pr-h { color: var(--red, #ef4444); }
</style>
