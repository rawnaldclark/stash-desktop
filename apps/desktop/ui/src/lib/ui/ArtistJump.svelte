<!-- An artist's name that goes to their page where only the name is known (a session's song): NameJump.svelte, for the artist. -->
<script lang="ts">
	import { artistTo, goToArtist } from './jump';
	import NameJump from './NameJump.svelte';

	let { name }: { name: string } = $props();
</script>

<NameJump {name} href={artistTo({ artist: name })} go={() => goToArtist({ artist: name })} />
