<!-- The one-time "What should the room call you?" before a first tune-in (lib/sessions/tune-in.svelte.ts). On the Sessions tab and on Home. -->
<script lang="ts">
	import { MAX_ROOM_NAME } from './session.svelte';
	import { tuneIn } from './tune-in.svelte';
</script>

{#if tuneIn.naming}
	<form class="ss-name" onsubmit={(e) => (e.preventDefault(), tuneIn.answer(tuneIn.draft))}>
		<label for="ss-name-in"><b>What should the room call you?</b><span class="ss-fine">The DJ and everyone tuned in see it. It’s kept on this computer.</span></label>
		<div class="ss-name-row">
			<!-- svelte-ignore a11y_autofocus -->
			<input id="ss-name-in" type="text" bind:value={tuneIn.draft} maxlength={MAX_ROOM_NAME} autocomplete="nickname" placeholder="Your name" autofocus />
			<button type="submit" class="btn">Tune in</button>
			<button type="button" class="btn ghost" onclick={() => tuneIn.answer('')}>Skip</button>
		</div>
	</form>
{/if}
