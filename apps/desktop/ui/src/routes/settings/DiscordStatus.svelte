<!-- Settings › Scrobbling: whether the song playing is shown on the listener's Discord profile. Only in a program that can
     tell Discord (the desktop window, in a build with Stash's Discord application): elsewhere there is no row. -->
<script lang="ts">
	import * as core from '../../lib/core';
	import { ui } from '../../lib/ui/state.svelte';
	import { prefs } from './prefs.svelte';

	async function set(on: boolean) {
		const was = prefs.discord;
		if (!was) return;
		prefs.discord = { ...was, on };
		try {
			prefs.discord = await core.setDiscordSettings(on);
		} catch {
			prefs.discord = was;
			ui.toast('That could not be changed just now. Try again.');
		}
	}
</script>

{#if prefs.discord?.available}
	<div class="set-card">
		<div class="set-row">
			<div class="set-lab">
				<span class="set-name" id="dc-l">Show what I’m playing on Discord</span>
				<span class="set-sub">Your Discord profile shows the song while it plays. Discord has to be open on this computer.</span>
			</div>
			<button type="button" class="sw" role="switch" aria-checked={prefs.discord.on} aria-labelledby="dc-l" onclick={() => prefs.discord && set(!prefs.discord.on)}><i></i></button>
		</div>
	</div>
{/if}
