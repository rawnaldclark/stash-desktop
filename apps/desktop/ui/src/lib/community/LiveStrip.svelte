<!-- Home's live strip: the sessions on the air as one row of cards (who, what is playing, how many are here; a click tunes in),
     then "Go live" and "All sessions" (the Sessions tab of /community, which also has Upcoming and the stations you follow). -->
<script lang="ts">
	import { onMount } from 'svelte';
	import { artUrl } from '../core';
	import Cover from '../ui/Cover.svelte';
	import Icon from '../ui/Icon.svelte';
	import { ui } from '../ui/state.svelte';
	import GoLive from '../sessions/GoLive.svelte';
	import NamePrompt from '../sessions/NamePrompt.svelte';
	import { directory, session } from '../sessions/session.svelte';
	import { hereText, playingText, stripCards } from '../sessions/strip';
	import { tuneIn } from '../sessions/tune-in.svelte';
	import { personColor } from '../sessions/words';
	import { community } from './key';

	const joined = community.joined;
	const cards = $derived(stripCards(directory.following, directory.live));
	let going = $state(false);
	const hosting = $derived(session.role === 'host' && session.inSession);

	function goLive() {
		if (hosting) return void ui.setTab('room');
		if ($joined === false) return void ui.toast('Join Community first: it’s how your station is yours.');
		going = true;
	}
	const art = (c: (typeof cards)[number]) => artUrl(c.live.track?.art);
	const mine = (c: (typeof cards)[number]) => session.inSession && session.station?.id === c.station.id;

	onMount(() => {
		const back = () => document.visibilityState === 'visible' && void directory.load({ ifStale: true });
		document.addEventListener('visibilitychange', back);
		return () => document.removeEventListener('visibilitychange', back);
	});
</script>

<p class="cm-cap">Live now{#if cards.length}<span>{cards.length}</span>{:else if directory.live !== null}<span>nobody right now</span>{/if}</p>
<NamePrompt />
<div class="lv-wrap">
	<div class="lv-row" aria-label="Live sessions">
		{#each cards as c (c.station.id)}
			<button type="button" class="lv" disabled={c.live.full && !mine(c)} aria-label="Tune in to {c.station.name}, {hereText(c.live.listeners)}" onclick={() => void tuneIn.start(c.station.id)}>
				<span class="lv-a">
					{#if art(c)}<Cover artwork={[{ url: art(c)! }]} seed={c.station.name} min={120} />{:else}<span class="lv-g" style="--c1: {personColor(c.station.id)}; --c2: {personColor(c.station.id.split('').reverse().join(''))}" aria-hidden="true"></span>{/if}
					<span class="lv-b">LIVE</span>
				</span>
				<span class="lv-t">
					<b>{c.station.name}</b>
					<i>{playingText(c.live)}</i>
					<em>{c.station.hostName ? `${c.station.hostName} · ` : ''}{hereText(c.live.listeners)}</em>
				</span>
				<span class="lv-go">{c.live.full && !mine(c) ? 'Full' : mine(c) ? (session.role === 'host' ? 'Yours' : 'Listening') : 'Listen'}</span>
			</button>
		{/each}
		<button type="button" class="lv lv-end" onclick={goLive}>
			<span class="lv-ic" aria-hidden="true"><Icon name="sensors" /></span>
			<span class="lv-t"><b>{hosting ? 'You’re live' : 'Go live'}</b><i>{hosting ? 'Open the booth' : 'Play your own station'}</i></span>
		</button>
		<a class="lv lv-end" href="/community?tab=sessions">
			<span class="lv-ic" aria-hidden="true"><Icon name="groups" /></span>
			<span class="lv-t"><b>All sessions</b><i>Upcoming and the stations you follow</i></span>
		</a>
	</div>
</div>
{#if going}<GoLive onclose={() => ((going = false), void directory.load())} />{/if}

<style>
	.lv-row { display: flex; gap: 10px; overflow-x: auto; scrollbar-width: none; margin: 0 -2px; padding: 2px; }
	.lv-row::-webkit-scrollbar { display: none; }
	.lv { flex: 0 0 auto; display: flex; align-items: center; gap: 12px; width: 300px; height: 72px; padding: 0 12px 0 8px; border-radius: 12px; background: color-mix(in srgb, var(--wp-text) 6%, transparent); border: 1px solid var(--wp-line); text-align: left; transition: background-color 150ms var(--ease-standard); }
	.lv:disabled { opacity: .6; }
	@media (hover: hover) and (pointer: fine) { .lv:hover:not(:disabled) { background: color-mix(in srgb, var(--wp-text) 10%, transparent); } }
	.lv-a { position: relative; width: 56px; height: 56px; flex: none; border-radius: 8px; overflow: clip; display: block; }
	.lv-a :global(.cv), .lv-g { display: block; width: 100%; height: 100%; object-fit: cover; }
	.lv-g { background: linear-gradient(135deg, var(--c1, #7c3aed), var(--c2, #1a1a2e)); }
	.lv-b { position: absolute; left: 4px; bottom: 4px; padding: 0 5px; border-radius: 4px; background: var(--red, #ff4d5e); color: #fff; font: 700 9.5px/15px var(--font-body); letter-spacing: .06em; }
	.lv-t { flex: 1; min-width: 0; display: grid; }
	.lv-t b { font: 600 14px/1.3 var(--font-body); color: var(--wp-text); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
	.lv-t i { font: 400 12px/1.35 var(--font-body); color: var(--wp-text-2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
	.lv-t em { font: 400 12px/1.35 var(--font-body); font-style: normal; color: var(--wp-num); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
	.lv-go { flex: none; height: 30px; padding: 0 12px; border-radius: 999px; background: var(--wp-text); color: #121212; font: 600 12.5px/30px var(--font-body); }
	.lv-end { width: 230px; background: transparent; border: 1.5px dashed var(--wp-line-2); }
	.lv-ic { display: grid; place-items: center; width: 40px; height: 40px; margin-left: 8px; border-radius: 50%; flex: none; color: var(--wp-text-2); background: var(--wp-hover); }
	.lv-ic :global(.ic) { width: 22px; height: 22px; }
	@media (hover: hover) and (pointer: fine) { .lv-end:hover .lv-ic { color: var(--acc-text); } }
</style>
