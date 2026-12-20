<!-- The last card of Home's Community shelf (the app's "Share yours"): opens the picker. Drawn as Library's "New playlist" card. -->
<script lang="ts">
	import Icon from '../ui/Icon.svelte';
	import { composer } from './posting.svelte';
</script>

<button type="button" class="card card-new cm-share" aria-haspopup="dialog" onclick={() => composer.pick()}>
	<span class="tile new-tile" aria-hidden="true"><Icon name="add" /></span>
	<b>Share yours</b>
	<i>A song or playlist</i>
</button>
