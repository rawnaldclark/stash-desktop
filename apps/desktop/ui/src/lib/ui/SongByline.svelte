<!-- A song's artist and album as links (Now playing, the player bar): each to its page when the song knows it, else to the page a
     search finds for the name (NameJump.svelte). A song that names no album shows its artist alone. -->
<script lang="ts">
	import { albumHref, albumLink, artistLink, type LibraryItem } from '../identity';
	import Credit from './Credit.svelte';
	import { albumTo as albumAt, goToAlbum } from './jump';
	import NameJump from './NameJump.svelte';

	let { item }: { item: Pick<LibraryItem, 'title' | 'artist' | 'album' | 'isrc' | 'durationMs' | 'artistRefs' | 'albumRefs'> } = $props();

	const albumTo = $derived(albumLink(item));
</script>

<Credit credit={item.artist} to={artistLink(item)} search />{#if item.album}<span class="sep">{' · '}</span>{#if albumTo}<a href={albumHref(albumTo)} title="Go to {item.album}">{item.album}</a>{:else}<NameJump name={item.album} href={albumAt(item)} go={() => goToAlbum(item)} />{/if}{/if}
