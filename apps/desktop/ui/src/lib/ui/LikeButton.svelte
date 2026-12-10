<!--
	The like button: a plus in a circle; liked, the circle fills with the record's colour and the plus turns into a check
	(the owner's pick, 2026-12-09). A real toggle button for screen readers. Its class is still "heart": the lists and
	the bars size and place it by that name.
-->
<script lang="ts">
	import type { LibraryItem } from '../api';
	import { L } from './state.svelte';

	let { item, class: cls = '' }: { item: LibraryItem | null | undefined; class?: string } = $props();
	const liked = $derived(item ? L.isLiked(item) : false);
</script>

<button
	type="button"
	class="heart {cls}"
	class:on={liked}
	disabled={!item}
	aria-pressed={liked}
	aria-label={liked ? 'Unlike' : 'Like'}
	title={liked ? 'Unlike' : 'Like'}
	onclick={(e) => {
		e.stopPropagation();
		if (item) void L.toggleLike(item);
	}}
>
	<svg class="ic lk" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
		<circle class="lk-c" cx="12" cy="12" r="9.2" />
		<path class="lk-m lk-p" d="M12 7.6v8.8M7.6 12h8.8" />
		<path class="lk-m lk-k" d="M7.8 12.3l2.9 2.9 5.5-6" />
	</svg>
</button>
