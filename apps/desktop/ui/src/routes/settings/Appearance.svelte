<!-- Settings › Appearance: the theme, pure black, Home's layout, Search's moods and genres, and whether Stash keeps playing in the tray when its window is closed. -->
<script lang="ts">
	import * as core from '../../lib/core';
	import { ui } from '../../lib/ui/state.svelte';
	import { applyAppearance, readAppearance, saveAppearance, type Appearance, type ThemeChoice } from '../../lib/ui/theme';
	import { MT } from '../../lib/desktop/moods.svelte';
	import { prefs } from './prefs.svelte';

	let look = $state<Appearance>(readAppearance());
	function setLook(a: Appearance) {
		look = a;
		saveAppearance(a);
		applyAppearance(a);
		ui.theme = a.theme;
	}
	const THEMES: [ThemeChoice, string][] = [
		['dark', 'Dark'],
		['light', 'Light'],
		['system', 'Automatic']
	];

	async function setTray(on: boolean) {
		prefs.tray = on;
		try {
			prefs.tray = (await core.setWindowSettings(on)).tray;
		} catch {
			prefs.tray = !on;
		}
	}
</script>

<div class="set-card">
	<div class="set-row">
		<div class="set-lab"><span class="set-name" id="th-l">Theme</span></div>
		<div class="seg" role="group" aria-labelledby="th-l">
			{#each THEMES as [id, label] (id)}
				<button type="button" class="seg-i" aria-pressed={look.theme === id} onclick={() => setLook({ ...look, theme: id })}>{label}</button>
			{/each}
		</div>
	</div>
	<div class="set-row">
		<div class="set-lab"><span class="set-name" id="bk-l">Pure black</span><span class="set-sub">For OLED screens</span></div>
		<button type="button" class="sw" role="switch" aria-checked={look.black} aria-labelledby="bk-l" onclick={() => setLook({ ...look, black: !look.black })}><i></i></button>
	</div>
	<div class="set-row">
		<div class="set-lab"><span class="set-name" id="hl-l">Home layout</span><span class="set-sub">Put Home’s sections in the order you like, or hide the ones you don’t use</span></div>
		<button type="button" class="btn ghost" aria-label="Edit Home layout" aria-haspopup="dialog" onclick={() => (ui.layout = true)}>Edit</button>
	</div>
	{#if !ui.local}
		<div class="set-row">
			<div class="set-lab"><span class="set-name" id="mg-l">Moods & genres in Search</span><span class="set-sub">Tiles to browse before you type, from YouTube Music</span></div>
			<button type="button" class="sw" role="switch" aria-checked={MT.shown} aria-labelledby="mg-l" onclick={() => MT.show(!MT.shown)}><i></i></button>
		</div>
	{/if}
	{#if !core.measuring}
		<div class="set-row">
			<div class="set-lab"><span class="set-name" id="tray-l">Keep playing when closed</span><span class="set-sub">Stash stays in the tray</span></div>
			<button type="button" class="sw" role="switch" aria-checked={prefs.tray === true} aria-labelledby="tray-l" disabled={prefs.tray === null} onclick={() => prefs.tray !== null && setTray(!prefs.tray)}><i></i></button>
		</div>
	{/if}
</div>
