<!-- An artist's or album's name that goes to its page for a song that came as its words only (an imported song, a session's): looked
     up when it is clicked (jump.ts). With no page found, or no answer in time, it is a search for the name, which is also where the
     link itself points (a middle click, a new tab). -->
<script lang="ts">
	let { name, href, go }: { name: string; href: string; go: () => Promise<void> } = $props();
	let busy = $state(false);

	function click(e: MouseEvent) {
		if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
		e.preventDefault();
		if (busy) return;
		busy = true;
		void go().finally(() => (busy = false));
	}
</script>

<a class="aj" class:busy {href} title="Go to {name}" onclick={click}>{name}</a>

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
