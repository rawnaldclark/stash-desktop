<!-- Format of the song playing: the badge ("FLAC · 24-bit/44.1 kHz"), a button that opens the signal path under it: the format, the
     source (an add-on's stream and what it said), the verdict (Bit-perfect, Lossless, Resampled to 48 kHz...), the output, the
     equalizer, speed and tuning, from what the core's audio engine reports. `kind` 'bar' is the player bar's third line (the web
     player's small badge), 'fs' the Now playing one. The panel is the speed panel's kind: Escape and a click outside close it. -->
<script lang="ts">
	import { formatLabel, pathRows, verdict } from './signal';
	import { shownTuning } from './speed';
	import { L, S } from './state.svelte';

	let { kind = 'bar' }: { kind?: 'bar' | 'fs' } = $props();

	let open = $state(false);
	let btn = $state<HTMLButtonElement>();
	let panel = $state<HTMLElement>();
	let pos = $state({ x: 0, y: 0 });

	const fmt = $derived(formatLabel(S.v.signal, S.v.sourceBitDepth));
	const says = $derived(verdict(S.v.signal, S.v.speed ?? 1));
	const tuned = $derived(S.v.signal?.equalized && S.v.eq.describe ? `. Your equalizer: ${S.v.eq.describe}.` : '');
	const title = $derived(fmt ? `Playing as ${fmt}${says ? ` · ${says.word}` : ''}${tuned}` : undefined);
	const addonName = $derived.by(() => {
		const id = S.v.servedBy;
		return id ? (L.sources.find((a) => a.id === id)?.name ?? 'An add-on') : null;
	});
	const rows = $derived(pathRows({ signal: S.v.signal, sourceBitDepth: S.v.sourceBitDepth, addonName, tier: S.v.tier, eq: S.v.eq.describe, speed: S.v.speed, tuning: shownTuning(S.v.tuning, S.v.tuningAvailable) }));

	/** The panel lives in the window's frame (its colours are set there): the player bar clips what is inside it. */
	function above(node: HTMLElement) {
		(btn?.closest('.wp-frame') ?? document.body).appendChild(node);
		return { destroy: () => node.remove() };
	}
	function place() {
		if (!btn || !panel) return;
		const b = btn.getBoundingClientRect();
		const p = panel.getBoundingClientRect();
		const x = Math.max(8, Math.min(b.left, window.innerWidth - p.width - 8));
		const y = kind === 'bar' ? b.top - p.height - 8 : b.bottom + 8;
		pos = { x, y: Math.max(8, Math.min(y, window.innerHeight - p.height - 8)) };
	}
	function close(back = false) {
		open = false;
		if (back) btn?.focus();
	}
	$effect(() => {
		if (!open || !panel) return;
		place();
		const outside = (e: PointerEvent) => {
			if (!panel?.contains(e.target as Node) && !btn?.contains(e.target as Node)) close();
		};
		const keys = (e: KeyboardEvent) => {
			if (e.key === 'Escape') {
				e.stopPropagation();
				close(true);
			}
		};
		const again = () => place();
		document.addEventListener('pointerdown', outside, true);
		document.addEventListener('keydown', keys, true);
		window.addEventListener('resize', again);
		return () => {
			document.removeEventListener('pointerdown', outside, true);
			document.removeEventListener('keydown', keys, true);
			window.removeEventListener('resize', again);
		};
	});
	// The song changed to one with no badge: nothing to explain.
	$effect(() => {
		if (!fmt) open = false;
	});
</script>

{#if fmt}
	{@const [codec, detail] = fmt.split(' · ')}
	<span class="sig sig-{kind}">
		<button type="button" bind:this={btn} class="sig-b" {title} aria-label="Signal path: {fmt}" aria-haspopup="dialog" aria-expanded={open} onclick={(e) => { e.stopPropagation(); open = !open; }}>
			<span class="fmt" class:b-fmt={kind === 'bar'}>{codec}{#if detail}<span class="fmt-d">{` · ${detail}`}</span>{/if}</span>
		</button>
	</span>
{/if}

{#if open && fmt}
	<div class="sig-p" use:above role="dialog" aria-label="Signal path" bind:this={panel} style="left: {pos.x}px; top: {pos.y}px">
		<dl>
			{#each rows as r (r.label)}
				<dt>{r.label}</dt>
				<dd style={r.color ? `color:${r.color}` : undefined} class:tint={!!r.color}>{r.value}</dd>
			{/each}
		</dl>
	</div>
{/if}

<style>
	/* the badge is the web player's own (.fmt, .b-fmt in shell.css), now inside a button */
	.sig { display: flex; align-items: center; min-width: 0; max-width: 100%; }
	.sig-b { display: flex; min-width: 0; max-width: 100%; padding: 0; background: none; border: 0; border-radius: 6px; cursor: pointer; color: inherit; }
	.sig-b .fmt { flex: 0 1 auto; min-width: 0; transition: border-color 150ms, color 150ms; }
	.sig-b:hover .fmt, .sig-b[aria-expanded='true'] .fmt { border-color: var(--wp-text-2); color: var(--wp-text); }
	.sig-bar { margin-top: 3px; }
	.sig-bar .b-fmt { margin-top: 0; }
	.sig-fs { justify-content: center; margin-top: 8px; }
	.sig-p { position: fixed; z-index: 60; width: 280px; max-width: calc(100vw - 16px); padding: 12px 14px; border-radius: 14px; background: var(--wp-field); border: 1px solid var(--wp-line-2); box-shadow: var(--shadow-card); color: var(--wp-text); }
	dl { display: grid; grid-template-columns: auto 1fr; gap: 6px 14px; margin: 0; }
	dt { color: var(--wp-text-2); font: 500 12px/1.4 var(--font-body); }
	dd { margin: 0; font: 600 12px/1.4 var(--font-body); overflow-wrap: anywhere; font-variant-numeric: tabular-nums; }
	/* the verdict colours are the app's, made for its dark surfaces: on the light theme they are darkened to hold their contrast
	   (vite.config.ts's themeSwitch makes this follow Settings > Appearance as well as the system) */
	@media (prefers-color-scheme: light) { .tint { filter: brightness(.55) saturate(1.6); } }
</style>
