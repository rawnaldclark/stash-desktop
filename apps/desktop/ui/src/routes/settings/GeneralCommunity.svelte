<!-- Settings › General: whether Home shows Community (its live sessions, and the playlists, mixes and songs people posted). Off, Home has
     no Community section and nothing is asked of the share service. Only in the streaming app: local-files mode has no Community. -->
<script lang="ts">
	import { onMount } from 'svelte';
	import { communityHome } from '../../lib/community/home.svelte';

	onMount(() => void communityHome.load());
</script>

<div class="set-card gen-cm">
	<div class="set-row">
		<div class="set-lab">
			<span class="set-name" id="cm-l">Community on Home</span>
			<span class="set-sub">Who is live, and playlists, mixes and songs other people posted. Sessions are under Community.</span>
		</div>
		<button type="button" class="sw" role="switch" aria-checked={communityHome.on !== false} aria-labelledby="cm-l" disabled={communityHome.on === null} onclick={() => communityHome.on !== null && void communityHome.set(!communityHome.on)}><i></i></button>
	</div>
</div>

<style>
	.gen-cm { margin-top: 16px; }
</style>
