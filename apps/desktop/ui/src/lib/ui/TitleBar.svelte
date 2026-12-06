<!-- The window's own top bar (the owner's ask, 12-02: no system frame in the Windows accent colour). The bar moves the window
     (`data-tauri-drag-region`; a double-click maximizes), and its three buttons ask the core to minimize, maximize or restore, and
     close the window, as the page asks for the mini player: through the core (`POST /api/window`), never the shell directly.
     Shown only in the desktop shell; a plain browser (the dev server) has its own frame. No name in it: the sidebar's STASH
     mark sits right below, and a plain "Stash" over it read as leftover system text (the owner, 12-02). -->
<script lang="ts">
	import { onMount } from 'svelte';
	import { showView } from '../core';

	let maximized = $state(false);
	// The window fills the screen's work area: maximized (the shell says nothing of it to the page, so the page measures).
	const measure = () => {
		maximized = window.outerWidth >= screen.availWidth - 2 && window.outerHeight >= screen.availHeight - 2;
	};
	onMount(() => {
		measure();
		window.addEventListener('resize', measure);
		return () => window.removeEventListener('resize', measure);
	});
	const ask = (view: 'minimize' | 'maximize' | 'close') => void showView(view).catch(() => {});
</script>

<div class="tb" data-tauri-drag-region>
	<span class="tb-drag" data-tauri-drag-region></span>
	<div class="tb-ctl">
		<button type="button" class="tb-b" aria-label="Minimize" title="Minimize" onclick={() => ask('minimize')}>
			<svg viewBox="0 0 10 10" aria-hidden="true"><path d="M0 5.5h10" /></svg>
		</button>
		<button type="button" class="tb-b" aria-label={maximized ? 'Restore' : 'Maximize'} title={maximized ? 'Restore' : 'Maximize'} onclick={() => ask('maximize')}>
			{#if maximized}
				<svg viewBox="0 0 10 10" aria-hidden="true"><path d="M2.5 2.5V.5h7v7h-2M.5 2.5h7v7h-7z" /></svg>
			{:else}
				<svg viewBox="0 0 10 10" aria-hidden="true"><path d="M.5.5h9v9h-9z" /></svg>
			{/if}
		</button>
		<button type="button" class="tb-b tb-x" aria-label="Close" title="Close" onclick={() => ask('close')}>
			<svg viewBox="0 0 10 10" aria-hidden="true"><path d="M.5.5l9 9M9.5.5l-9 9" /></svg>
		</button>
	</div>
</div>

<style>
	.tb {
		position: absolute; inset: 0 0 auto 0; height: var(--tb-h); z-index: 50;
		display: flex; align-items: center; background: var(--wp-side); color: var(--wp-text-2);
		user-select: none; -webkit-user-select: none;
	}
	.tb-drag { flex: 1; align-self: stretch; }
	.tb-ctl { display: flex; align-self: stretch; }
	.tb-b { width: 46px; display: grid; place-items: center; color: var(--wp-text-2); transition: background-color .1s, color .1s; }
	.tb-b svg { width: 10px; height: 10px; fill: none; stroke: currentColor; stroke-width: 1; shape-rendering: crispEdges; }
	.tb-x svg { shape-rendering: geometricPrecision; }
	.tb-b:hover { background: var(--wp-hover); color: var(--wp-text); }
	.tb-b:active { background: var(--wp-line-2); }
	/* Windows' own close red, with white. */
	.tb-x:hover { background: #c42b1c; color: #fff; }
	.tb-x:active { background: #b22a1d; color: #fff; }
	.tb-b:focus-visible { outline-offset: -2px; }
</style>
