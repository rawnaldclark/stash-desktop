<!-- An artist's name that goes to their page for a song that came as its words only (a session's song): looked up when it is
     clicked (artist-jump.ts). With no page found, or no answer in time, it is a search for the name, which is also where the
     link itself points (a middle click, a new tab). -->
<script lang="ts">
	import { goto } from '$app/navigation';
	import { searchApi } from '../app';
	import { artistHref } from '../identity';
	import { artistPage } from './artist-jump';

	let { name }: { name: string } = $props();
	let busy = $state(false);
	const href = $derived(`/search?q=${encodeURIComponent(name)}`);

	async function go(e: MouseEvent) {
		if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
		e.preventDefault();
		if (busy) return;
		busy = true;
		const asked = name;
		const to = await artistPage(asked, (q) => searchApi.search(q));
		busy = false;
		void goto(to ? artistHref(to) : `/search?q=${encodeURIComponent(asked)}`);
	}
</script>

<a class="aj" class:busy {href} title="Go to {name}" onclick={go}>{name}</a>

<style>
	.aj {
		color: inherit;
		text-decoration: none;
	}
	.aj:hover {
		color: var(--wp-text);
		text-decoration: underline;
		text-underline-offset: 0.2em;
	}
	.aj.busy {
		cursor: progress;
		opacity: 0.7;
	}
</style>
