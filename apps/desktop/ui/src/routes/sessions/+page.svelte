<!-- /sessions: Sessions moved under Community (its Sessions tab). An old link, a bookmark or a history entry lands there. -->
<script lang="ts">
	import { onMount } from 'svelte';
	import { goto } from '$app/navigation';

	// The app is client-rendered only (+layout.ts): a redirect from the page itself, replacing this entry so Back doesn't return here.
	onMount(() => void goto('/community?tab=sessions', { replaceState: true }));
</script>

<svelte:head><title>Sessions · Stash</title></svelte:head>
