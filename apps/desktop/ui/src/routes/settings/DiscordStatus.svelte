<!-- Settings › Scrobbling: whether the song playing is shown on the listener's Discord profile, and how it reads there. Only in
     a program that can tell Discord (the desktop window, in a build with Stash's Discord application): elsewhere there is no row. -->
<script lang="ts">
	import * as core from '../../lib/core';
	import { ui } from '../../lib/ui/state.svelte';
	import { prefs } from './prefs.svelte';

	const failed = () => ui.toast('That could not be changed just now. Try again.');

	async function set(on: boolean) {
		const was = prefs.discord;
		if (!was) return;
		prefs.discord = { ...was, on };
		try {
			prefs.discord = await core.setDiscordSettings(on);
		} catch {
			prefs.discord = was;
			failed();
		}
	}

	async function say(change: Partial<core.DiscordWords>) {
		const was = prefs.discord;
		if (!was) return;
		const words = { ...was.words, ...change };
		prefs.discord = { ...was, words };
		try {
			prefs.discord = await core.setDiscordWords(words);
		} catch {
			prefs.discord = was;
			failed();
		}
	}

	const words = $derived(prefs.discord?.words);
	/** The short status as friends read it. */
	const reads = $derived.by(() => {
		if (!words) return '';
		const what = words.shows === 'artist' ? '[artist name]' : (words.shows === 'title' && words.title) || '[song name]';
		return `${words.playing ? 'Playing' : 'Listening to'} ${what}`;
	});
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
		{#if prefs.discord.on && words}
			<div class="set-row">
				<div class="set-lab">
					<span class="set-name" id="dcv-l">Status starts with</span>
				</div>
				<div class="seg" role="group" aria-labelledby="dcv-l">
					<button type="button" class="seg-i" aria-pressed={!words.playing} onclick={() => say({ playing: false })}>Listening to</button>
					<button type="button" class="seg-i" aria-pressed={words.playing} onclick={() => say({ playing: true })}>Playing</button>
				</div>
			</div>
			<div class="set-row">
				<div class="set-lab">
					<span class="set-name" id="dcs-l">Status shows</span>
					<span class="set-sub">Friends see “{reads}” in the member list</span>
				</div>
				<div class="seg" role="group" aria-labelledby="dcs-l">
					{#each [['song', 'Song'], ['artist', 'Artist'], ['title', 'Title']] as const as [id, label] (id)}
						<button type="button" class="seg-i" aria-pressed={words.shows === id} onclick={() => say({ shows: id })}>{label}</button>
					{/each}
				</div>
			</div>
			<div class="set-row">
				<div class="set-lab">
					<span class="set-name" id="dct-l">Title</span>
					<span class="set-sub">The top line on your profile. Leave it empty for the song’s name.</span>
				</div>
				<!-- Sent when the field is left or Enter is pressed, so nothing half typed reaches the profile. -->
				<input class="dev-input dc-title" type="text" maxlength="128" value={words.title} placeholder="Song name" aria-labelledby="dct-l" autocomplete="off" onchange={(e) => say({ title: e.currentTarget.value.trim() })} />
			</div>
		{/if}
	</div>
{/if}

<style>
	.dc-title { flex: 0 1 280px; }
</style>
