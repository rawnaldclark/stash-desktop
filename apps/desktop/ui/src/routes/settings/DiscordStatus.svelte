<!-- Settings › Scrobbling: whether the song playing is shown on the listener's Discord profile and how the Rich Presence
     card is formatted. Only in a program that can tell Discord (the desktop window, in a build with Stash's Discord
     application): elsewhere there is no row. -->
<script lang="ts">
	import * as core from '../../lib/core';
	import { ui } from '../../lib/ui/state.svelte';
	import { prefs } from './prefs.svelte';

	const SAMPLE = { title: 'Santeria', artist: 'Sublime', album: 'Sublime' };
	const TOKENS = ['{title}', '{artist}', '{album}'] as const;

	type TextField = 'custom_title' | 'details_template' | 'state_template' | 'large_text_template';

	let customTitle = $state('');
	let detailsTemplate = $state('');
	let stateTemplate = $state('');
	let largeTextTemplate = $state('');
	let activeField = $state<TextField>('state_template');
	let syncedFromServer = $state(false);

	$effect(() => {
		const d = prefs.discord;
		if (!d) return;
		if (!syncedFromServer) {
			customTitle = d.custom_title ?? '';
			detailsTemplate = d.details_template ?? '';
			stateTemplate = d.state_template ?? '';
			largeTextTemplate = d.large_text_template ?? '';
			syncedFromServer = true;
		}
	});

	function renderTemplate(template: string, fallback: string): string {
		const trimmed = template.trim();
		if (!trimmed) return fallback;
		return trimmed
			.replace(/\{title\}/gi, SAMPLE.title)
			.replace(/\{artist\}/gi, SAMPLE.artist)
			.replace(/\{album\}/gi, SAMPLE.album)
			.trim();
	}

	const verb = $derived.by(() => {
		switch (prefs.discord?.activity_type) {
			case 'playing':
				return 'Playing';
			case 'watching':
				return 'Watching';
			default:
				return 'Listening to';
		}
	});

	const previewName = $derived(renderTemplate(customTitle, SAMPLE.title) || 'Stash');
	const previewDetails = $derived(renderTemplate(detailsTemplate, SAMPLE.title));
	const previewState = $derived(renderTemplate(stateTemplate, SAMPLE.artist));
	const previewLargeText = $derived(renderTemplate(largeTextTemplate, `${SAMPLE.album} · on Stash`));

	const previewShortStatus = $derived.by(() => {
		switch (prefs.discord?.status_display_type) {
			case 'name':
				return `${verb} ${previewName}`;
			case 'state':
				return `${verb} ${previewState || previewName}`;
			default:
				return `${verb} ${previewDetails || previewName}`;
		}
	});

	async function save(patch: core.DiscordSettingsUpdate) {
		const was = prefs.discord;
		if (!was) return;
		prefs.discord = { ...was, ...patch };
		try {
			const updated = await core.setDiscordSettings(patch);
			prefs.discord = updated;
			customTitle = updated.custom_title;
			detailsTemplate = updated.details_template;
			stateTemplate = updated.state_template;
			largeTextTemplate = updated.large_text_template;
		} catch {
			prefs.discord = was;
			customTitle = was.custom_title;
			detailsTemplate = was.details_template;
			stateTemplate = was.state_template;
			largeTextTemplate = was.large_text_template;
			ui.toast('That could not be changed just now. Try again.');
		}
	}

	function saveTextFields() {
		const d = prefs.discord;
		if (!d) return;
		const patch: core.DiscordSettingsUpdate = {};
		if (customTitle.trim() !== d.custom_title) patch.custom_title = customTitle.trim();
		if (detailsTemplate.trim() !== d.details_template) patch.details_template = detailsTemplate.trim();
		if (stateTemplate.trim() !== d.state_template) patch.state_template = stateTemplate.trim();
		if (largeTextTemplate.trim() !== d.large_text_template) patch.large_text_template = largeTextTemplate.trim();
		if (Object.keys(patch).length > 0) {
			void save(patch);
		}
	}

	function insertToken(token: string) {
		const append = (cur: string) => (cur.trim().length > 0 ? `${cur.trimEnd()} ${token}` : token);
		if (activeField === 'custom_title') customTitle = append(customTitle);
		else if (activeField === 'details_template') detailsTemplate = append(detailsTemplate);
		else if (activeField === 'state_template') stateTemplate = append(stateTemplate);
		else largeTextTemplate = append(largeTextTemplate);
		saveTextFields();
	}

	function resetDefaults() {
		customTitle = '';
		detailsTemplate = '';
		stateTemplate = '';
		largeTextTemplate = '';
		void save({
			activity_type: 'listening',
			status_display_type: 'details',
			custom_title: '',
			details_template: '',
			state_template: '',
			large_text_template: '',
			show_timestamps: true,
			show_button: true,
		});
	}
</script>

{#if prefs.discord?.available}
	<div class="set-card">
		<div class="set-row">
			<div class="set-lab">
				<span class="set-name" id="dc-l">Show what I’m playing on Discord</span>
				<span class="set-sub">Your Discord profile shows the song while it plays. Discord has to be open on this computer.</span>
			</div>
			<button type="button" class="sw" role="switch" aria-checked={prefs.discord.on} aria-labelledby="dc-l" onclick={() => prefs.discord && save({ on: !prefs.discord.on })}><i></i></button>
		</div>

		{#if prefs.discord.on}
			<div class="set-row set-col">
				<div class="dc-preview" aria-label="Discord Rich Presence preview">
					<div class="dc-mini">{previewShortStatus}</div>
					<div class="dc-card">
						<div class="dc-head">{verb} <b>{previewName}</b></div>
						<div class="dc-body">
							<div class="dc-art" title={previewLargeText}>♫</div>
							<div class="dc-meta">
								{#if previewDetails}<div class="dc-title">{previewDetails}</div>{/if}
								{#if previewState}<div class="dc-line">{previewState}</div>{/if}
								<div class="dc-line dc-dim">{previewLargeText}</div>
								{#if prefs.discord.show_timestamps}
									<div class="dc-bar"><span>0:42</span><i><b></b></i><span>3:03</span></div>
								{/if}
							</div>
						</div>
						{#if prefs.discord.show_button}
							<div class="dc-btn">Listen on Stash</div>
						{/if}
					</div>
				</div>
			</div>

			<div class="set-row">
				<div class="set-lab">
					<span class="set-name" id="dc-type">Activity type</span>
					<span class="set-sub">Choose how Discord labels your status.</span>
				</div>
				<div class="seg" role="group" aria-labelledby="dc-type">
					<button type="button" class="seg-i" aria-pressed={prefs.discord.activity_type === 'listening'} onclick={() => save({ activity_type: 'listening' })}>Listening</button>
					<button type="button" class="seg-i" aria-pressed={prefs.discord.activity_type === 'playing'} onclick={() => save({ activity_type: 'playing' })}>Playing</button>
					<button type="button" class="seg-i" aria-pressed={prefs.discord.activity_type === 'watching'} onclick={() => save({ activity_type: 'watching' })}>Watching</button>
				</div>
			</div>

			<div class="set-row">
				<div class="set-lab">
					<span class="set-name" id="dc-display">Short status line</span>
					<span class="set-sub">Which line appears under your name in Discord member lists.</span>
				</div>
				<div class="seg" role="group" aria-labelledby="dc-display">
					<button type="button" class="seg-i" aria-pressed={prefs.discord.status_display_type === 'details'} onclick={() => save({ status_display_type: 'details' })}>Song</button>
					<button type="button" class="seg-i" aria-pressed={prefs.discord.status_display_type === 'state'} onclick={() => save({ status_display_type: 'state' })}>Artist</button>
					<button type="button" class="seg-i" aria-pressed={prefs.discord.status_display_type === 'name'} onclick={() => save({ status_display_type: 'name' })}>Title</button>
				</div>
			</div>

			<div class="set-row set-col">
				<div class="dc-fields">
					<label class="dc-field">
						<span class="dc-label">Rich Presence title</span>
						<input
							type="text"
							class="dev-input"
							maxlength="128"
							placeholder="{SAMPLE.title} (or e.g. Stash)"
							bind:value={customTitle}
							onfocus={() => (activeField = 'custom_title')}
							onblur={saveTextFields}
							onkeydown={(e) => e.key === 'Enter' && saveTextFields()}
						/>
					</label>
					<label class="dc-field">
						<span class="dc-label">Line 1 (details)</span>
						<input
							type="text"
							class="dev-input"
							maxlength="128"
							placeholder={'{title}'}
							bind:value={detailsTemplate}
							onfocus={() => (activeField = 'details_template')}
							onblur={saveTextFields}
							onkeydown={(e) => e.key === 'Enter' && saveTextFields()}
						/>
					</label>
					<label class="dc-field">
						<span class="dc-label">Line 2 / custom status (state)</span>
						<input
							type="text"
							class="dev-input"
							maxlength="128"
							placeholder={'{artist}'}
							bind:value={stateTemplate}
							onfocus={() => (activeField = 'state_template')}
							onblur={saveTextFields}
							onkeydown={(e) => e.key === 'Enter' && saveTextFields()}
						/>
					</label>
					<label class="dc-field">
						<span class="dc-label">Album / cover tooltip</span>
						<input
							type="text"
							class="dev-input"
							maxlength="128"
							placeholder={'{album} · on Stash'}
							bind:value={largeTextTemplate}
							onfocus={() => (activeField = 'large_text_template')}
							onblur={saveTextFields}
							onkeydown={(e) => e.key === 'Enter' && saveTextFields()}
						/>
					</label>
				</div>
				<div class="dc-tokens">
					<span class="set-sub">Insert token into active field:</span>
					<div class="chips">
						{#each TOKENS as token}
							<button type="button" class="dc-chip" onclick={() => insertToken(token)}>{token}</button>
						{/each}
					</div>
				</div>
			</div>

			<div class="set-row">
				<div class="set-lab">
					<span class="set-name" id="dc-ts">Show progress bar</span>
					<span class="set-sub">Include track start and end timestamps on the Discord card.</span>
				</div>
				<button type="button" class="sw" role="switch" aria-checked={prefs.discord.show_timestamps} aria-labelledby="dc-ts" onclick={() => prefs.discord && save({ show_timestamps: !prefs.discord.show_timestamps })}><i></i></button>
			</div>

			<div class="set-row">
				<div class="set-lab">
					<span class="set-name" id="dc-btn">Show “Listen on Stash” button</span>
					<span class="set-sub">Adds a link button to stashfm.app on your Rich Presence card.</span>
				</div>
				<button type="button" class="sw" role="switch" aria-checked={prefs.discord.show_button} aria-labelledby="dc-btn" onclick={() => prefs.discord && save({ show_button: !prefs.discord.show_button })}><i></i></button>
			</div>

			<div class="set-row">
				<span class="set-sub">Leave any text field blank to use Stash’s default.</span>
				<button type="button" class="set-clear" onclick={resetDefaults}>Reset to defaults</button>
			</div>
		{/if}
	</div>
{/if}

<style>
	.dc-preview { display: grid; gap: 8px; }
	.dc-mini { font: 500 12px/1.3 var(--font-body); color: var(--wp-text-2); padding-left: 2px; }
	.dc-card { display: grid; gap: 10px; padding: 12px 14px; border-radius: 10px; border: 1px solid var(--wp-line-2); background: var(--wp-field); }
	.dc-head { font: 500 11px/1.2 var(--font-body); letter-spacing: .04em; text-transform: uppercase; color: var(--wp-text-2); }
	.dc-head b { color: var(--wp-text); font-weight: 600; text-transform: none; letter-spacing: 0; }
	.dc-body { display: flex; align-items: center; gap: 12px; min-width: 0; }
	.dc-art { flex: none; width: 56px; height: 56px; border-radius: 8px; display: grid; place-items: center; background: var(--acc-wash); color: var(--acc-text); font-size: 22px; }
	.dc-meta { flex: 1; min-width: 0; display: grid; gap: 2px; }
	.dc-title { font: 600 14px/1.3 var(--font-body); color: var(--wp-text); overflow: clip; text-overflow: ellipsis; white-space: nowrap; }
	.dc-line { font: 400 13px/1.3 var(--font-body); color: var(--wp-text-2); overflow: clip; text-overflow: ellipsis; white-space: nowrap; }
	.dc-dim { opacity: .8; font-size: 12px; }
	.dc-bar { display: flex; align-items: center; gap: 6px; margin-top: 4px; font: 500 11px/1 var(--font-body); color: var(--wp-text-2); font-variant-numeric: tabular-nums; }
	.dc-bar i { flex: 1; height: 4px; border-radius: 999px; background: var(--wp-line-2); overflow: clip; }
	.dc-bar i b { display: block; width: 28%; height: 100%; background: var(--acc); border-radius: 999px; }
	.dc-btn { text-align: center; padding: 7px 12px; border-radius: 8px; border: 1px solid var(--wp-line-2); font: 600 12px/1 var(--font-body); color: var(--wp-text); opacity: .9; }
	.dc-fields { display: grid; grid-template-columns: repeat(auto-fit, minmax(240px, 1fr)); gap: 10px 14px; }
	.dc-field { display: grid; gap: 4px; min-width: 0; }
	.dc-label { font: 500 12px/1.3 var(--font-body); color: var(--wp-text-2); }
	.dc-tokens { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 8px; }
	.dc-chip { height: 26px; padding: 0 10px; border-radius: 999px; border: 1px solid var(--wp-line-2); background: var(--wp-field); color: var(--wp-text); font: 500 12px/1 var(--font-body); cursor: pointer; }
	@media (hover: hover) and (pointer: fine) { .dc-chip:hover { background: var(--wp-hover); } }
</style>
