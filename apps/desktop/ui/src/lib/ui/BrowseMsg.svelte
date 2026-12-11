<!-- The loading and failure lines of an album or artist page. -->
<script lang="ts">
	/** `why`: the core's own words for a failure that was not "not found" (Tidal's region or busy messages). */
	let { kind, state, retry, why = '' }: { kind: 'album' | 'artist'; state: 'loading' | 'missing' | 'failed'; retry: () => void; why?: string } = $props();
</script>

{#if state === 'loading'}
	<p class="s-hint" role="status">Loading</p>
{:else if state === 'missing'}
	<p class="s-hint" role="status">That {kind} isn’t here. <a class="lnk" href="/search">Search instead</a></p>
{:else if why}
	<p class="s-hint" role="alert">{why} <button type="button" class="lnk" onclick={retry}>Try again</button></p>
{:else}
	<p class="s-hint" role="alert">This {kind} didn’t load. The Stash core isn’t answering right now. <button type="button" class="lnk" onclick={retry}>Try again</button></p>
{/if}
