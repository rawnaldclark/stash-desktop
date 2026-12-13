<!-- The inline Join step a first vote opens: one line, one click. Nothing is sent before Join; after it the vote that was waiting is made. -->
<script lang="ts">
	import { ui } from '../ui/state.svelte';
	import { joinAndVote, joinStep } from './voting.svelte';

	let busy = $state(false);
	async function join() {
		if (busy) return;
		busy = true;
		try {
			await joinAndVote();
		} catch {
			ui.toast('Couldn’t join Community. Try again.');
		} finally {
			busy = false;
		}
	}
</script>

{#if joinStep.waiting}
	<div class="ij" role="status">
		<p class="ij-t"><b>Join Community to vote.</b> <span>Joining makes a private key on this computer so your votes count once. Nothing is sent until you join.</span></p>
		<button type="button" class="btn" disabled={busy} aria-busy={busy} onclick={join}>Join Community</button>
		<button type="button" class="btn ghost" onclick={() => (joinStep.waiting = null)}>Not now</button>
	</div>
{/if}

<style>
	.ij { display: flex; flex-wrap: wrap; align-items: center; gap: 10px 12px; margin: 0 0 16px; padding: 12px 16px; border-radius: 12px; background: var(--wp-hover); border: 1px solid var(--wp-line-2); }
	.ij-t { flex: 1 1 320px; min-width: 0; margin: 0; font: 400 13px/1.45 var(--font-body); color: var(--wp-text-2); }
	.ij-t b { color: var(--wp-text); font-weight: 600; }
	.ij :global(.btn:disabled) { opacity: .7; cursor: progress; }
</style>
