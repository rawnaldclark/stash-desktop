<!-- The frosted player bar (L, M). Song (with its format and signal path), transport + progress, panel toggles, speed, the equalizer,
     volume, Now playing. -->
<script lang="ts">
	import Cover from './Cover.svelte';
	import Icon from './Icon.svelte';
	import LikeButton from './LikeButton.svelte';
	import SaveButton from './SaveButton.svelte';
	import SpeedButton from './SpeedButton.svelte';
	import EqButton from './eq/EqButton.svelte';
	import ProgressBar from './ProgressBar.svelte';
	import SignalBadge from './SignalBadge.svelte';
	import SongByline from './SongByline.svelte';
	import Transport from './Transport.svelte';
	import Volume from './Volume.svelte';
	import { S, ui } from './state.svelte';
	import { onMount } from 'svelte';
	import { showView, windowInfo } from '../core';

	const s = $derived(S.v);
	/** Inside the desktop window there is a mini player to switch to. */
	let canMini = $state(false);
	onMount(() => {
		windowInfo().then(
			(w) => (canMini = w.mini),
			() => {}
		);
	});
</script>

{#if s.current}
	<div class="bar" role="group" aria-label="Player">
		<div class="bar-l">
			<a class="bar-cv" href="/now" aria-label="Open Now playing"><Cover artwork={s.current.artwork} seed={s.current.title} min={104} class="cv" eager /></a>
			<span class="bar-t"><span class="bar-ti"><b dir="auto">{s.current.title}</b><i dir="auto"><SongByline item={s.current} /></i></span>{#if ui.hosting && !s.listening}<a class="ss-bar-live" href="/community?tab=sessions" title="You're live on {ui.hosting}">LIVE · You’re on {ui.hosting}</a>{:else if s.listening && s.listenHeld && !s.playing}<a class="ss-bar-live held" href="/community?tab=sessions" title="Tuned in to {s.listening.station}">PAUSED · Play to go back to live</a>{:else if s.listening}<a class="ss-bar-live" href="/community?tab=sessions" title="Tuned in to {s.listening.station}, with {s.listening.host}">LIVE · {s.listening.station}</a>{:else}<SignalBadge kind="bar" />{/if}</span>
			<LikeButton item={s.current} class="bar-ib bar-like" />
			<SaveButton item={s.current} class="bar-ib" />
		</div>
		<div class="bar-c">
			<Transport kind="bar" />
			<ProgressBar wave />
		</div>
		<div class="bar-r">
			<button type="button" class="bar-ib b-lyr" class:open={ui.panelOpen && ui.panelTab === 'lyrics'} aria-pressed={ui.panelOpen && ui.panelTab === 'lyrics'} aria-label="Lyrics" title="Lyrics" onclick={() => ui.toggleTab('lyrics')}><Icon name="lyrics" /></button>
			<button type="button" class="bar-ib b-que" class:open={ui.panelOpen && ui.panelTab === 'next'} aria-pressed={ui.panelOpen && ui.panelTab === 'next'} aria-label="Up next" title="Up next" onclick={() => ui.toggleTab('next')}><Icon name="queue_music" /></button>
			<SpeedButton />
			<EqButton />
			<Volume />
			{#if canMini}<button type="button" class="bar-ib b-mini" aria-label="Mini player" title="Mini player" onclick={() => void showView('mini').catch(() => {})}><Icon name="picture_in_picture_alt" /></button>{/if}
			<a class="bar-ib b-full" href="/now" aria-label="Open Now playing" title="Now playing"><Icon name="open_in_full" /></a>
		</div>
	</div>
{/if}
