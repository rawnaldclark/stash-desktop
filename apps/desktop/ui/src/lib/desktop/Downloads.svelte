<!-- Library › Downloads: the songs your add-ons could not find first, when there are any (NotFound.svelte), then songs saved to this computer, and those on their way. What is saved plays with no connection; the
     rest plays through the add-ons until it is saved. A song is saved from its menu, or a whole list from Liked or a playlist. -->
<script lang="ts">
	import { fold } from '../identity';
	import { onMount, untrack } from 'svelte';
	import { itemOfRow, library, player } from '../app';
	import * as core from '../core';
	import Icon from '../ui/Icon.svelte';
	import TrackRow from '../ui/TrackRow.svelte';
	import WindowRows from '../ui/WindowRows.svelte';
	import { P, type PickList } from '../ui/pick.svelte';
	import type { LibraryItem } from '../api';
	import { songs } from '../ui/format';
	import { ui } from '../ui/state.svelte';
	import { trouble } from './folders.svelte';
	import { NF } from './unfound.svelte';
	import NotFound from './NotFound.svelte';
	import { page } from '$app/state';

	const PAGE = 300;
	let d = $state<core.Downloads | null>(null);
	let shown = $state(PAGE);
	let picking = $state(false);
	let savedBefore = -1;
	let failedBefore = 0;

	/** What is typed in the library's search box: only the downloads that match are listed. */
	let { q = '' }: { q?: string } = $props();
	const needle = $derived(fold(q));

	async function read() {
		try {
			let next = await core.downloads(0, needle ? 500 : shown);
			// Searching looks through every download, not only the ones shown so far: the rest are read too.
			if (needle) {
				const all = [...next.rows];
				while (all.length % 500 === 0 && all.length > 0) {
					const more = await core.downloads(all.length, 500);
					if (!more.rows.length) break;
					all.push(...more.rows);
				}
				next = { ...next, rows: all };
			}
			// Songs that became files: the library's lists show them as files from now on.
			if (savedBefore >= 0 && next.counts.saved > savedBefore) void library.reload();
			savedBefore = next.counts.saved;
			// A song that could not be saved may now be known not to play.
			if (next.counts.failed > failedBefore) void NF.refresh();
			failedBefore = next.counts.failed;
			d = next;
		} catch {
			/* the core said nothing new: the list stays as it was */
		}
	}

	onMount(() => {
		let gone = false;
		let timer: ReturnType<typeof setTimeout>;
		// Every second while something is on its way, else every few seconds (a song may be put on the list from a menu).
		const tick = async () => {
			await read();
			if (gone) return;
			const busy = !!d && d.counts.queued + d.counts.saving > 0;
			timer = setTimeout(tick, busy ? 1000 : 4000);
		};
		void tick();
		return () => {
			gone = true;
			clearTimeout(timer);
		};
	});

	const every = $derived(d?.rows ?? []);
	const rows = $derived(needle ? every.filter((r) => fold(`${r.title} ${r.artist} ${r.album ?? ''}`).includes(needle)) : every);
	// A new search reads the list at once, not at the next tick.
	$effect(() => {
		void needle;
		untrack(() => void read());
	});
	const items = $derived(rows.map((r) => itemOfRow(r)));
	const total = $derived(d ? d.counts.queued + d.counts.saving + d.counts.saved + d.counts.failed : 0);
	const failed = $derived(rows.filter((r) => r.state === 'failed'));

	const mb = (bytes: number | null) => (bytes ? `${(bytes / 1_048_576).toFixed(bytes < 10_485_760 ? 1 : 0)} MB` : '');
	function status(r: core.DownloadRow): string {
		if (r.state === 'saving') {
			const now = d?.now?.id === r.id ? d.now : null;
			return now?.of ? `Saving ${Math.floor((now.bytes / now.of) * 100)} %` : now ? `Saving ${mb(now.bytes)}` : 'Saving';
		}
		if (r.state === 'queued') return 'Waiting';
		if (r.state === 'failed') return 'Not saved';
		return [r.codec?.toUpperCase().replace('PCM', 'WAV'), mb(r.bytes)].filter(Boolean).join(' · ') || 'Saved';
	}
	const summary = $derived.by(() => {
		if (!d) return '';
		const c = d.counts;
		const parts = [];
		if (c.saving + c.queued) parts.push(`${songs(c.saving + c.queued)} on the way`);
		if (c.failed) parts.push(`${c.failed} not saved`);
		parts.push(`${songs(c.saved)} saved`);
		return parts.join(' · ');
	});

	const play = (i: number) => void player.playItems(items, i, { from: 'Downloads' });
	async function retry() {
		try {
			d = await core.retrySaving();
		} catch (e) {
			ui.toast(trouble(e));
		}
	}
	/** Opens an extension's verification page (a window of its own); where that cannot open, Settings has the steps. */
	let verifying = $state('');
	async function verify(key: string, name: string) {
		verifying = key;
		try {
			const r = await core.mornyeVerify(key);
			if (r.ready) ui.toast(`${name} is verified: its songs go on`);
			else if (!r.window) ui.toast(`Open Settings, Mornye extensions, ${name}, Verify`);
			await read();
		} catch (e) {
			ui.toast(trouble(e));
		} finally {
			verifying = '';
		}
	}
	// Said once when an extension starts to wait, wherever the list is looked at from.
	let toldVerify = '';
	$effect(() => {
		const names = (d?.verify ?? []).map((v) => v.name).join(', ');
		if (names && names !== toldVerify) ui.toast(`${names} needs verifying again: the other downloads go on`);
		toldVerify = names;
	});
	async function pause(on: boolean) {
		try {
			d = await core.pauseSaving(on);
		} catch (e) {
			ui.toast(trouble(e));
		}
	}
	async function change() {
		picking = true;
		try {
			d = await core.setDownloadsFolder({ pick: true });
		} catch (e) {
			ui.toast(trouble(e));
		} finally {
			picking = false;
		}
	}
	const extra = (r: core.DownloadRow) => ({ download: r.state === 'saved' ? ('saved' as const) : ('waiting' as const) });
	/** Songs picked here can be taken off this computer (or off the list waiting) together. */
	const pick: PickList = {
		scope: 'downloads',
		count: () => items.length,
		between: (a, b) => items.slice(a, b + 1),
		from: 'Downloads',
		// One song: by its state. Several: each by its own (the menu offers not saving the ones on the way, and deleting
		// the saved ones, apart).
		extra: (places) => {
			if (places.length === 1) return rows[places[0]] ? extra(rows[places[0]]) : {};
			const saved: LibraryItem[] = [];
			const waiting: LibraryItem[] = [];
			for (const p of places) {
				const r = rows[p];
				if (r) (r.state === 'saved' ? saved : waiting).push(items[p]);
			}
			return { downloads: { saved, waiting } };
		}
	};
	// The list is read again every second, in an order that follows each song's state: when the songs at the places
	// change, the picks go.
	const idsNow = $derived(rows.map((r) => r.id).join(','));
	$effect(() => {
		void idsNow;
		untrack(() => P.forget('downloads'));
	});
</script>

{#if d}
	{#key `${page.url.searchParams.get('song')}:${page.url.searchParams.get('n')}`}<NotFound />{/key}
	{#if total}
		<div class="lib-actions">
			<button type="button" class="act-play" aria-label="Play your downloads" disabled={!items.length} onclick={() => void player.playAll(items, { from: 'Downloads' })}><Icon name="play_arrow" /></button>
			<button type="button" class="act-ib" aria-label="Shuffle your downloads" title="Shuffle" disabled={!items.length} onclick={() => void player.shuffleAll(items, { from: 'Downloads' })}><Icon name="shuffle" /></button>
			<span class="lib-count">{summary}</span>
			{#if d.paused}
				<button type="button" class="btn" onclick={() => pause(false)}><Icon name="play_arrow" />Resume</button>
			{:else if d.counts.queued || d.counts.saving || d.now}
				<button type="button" class="btn ghost" onclick={() => pause(true)}><Icon name="pause" />Pause</button>
			{/if}
			{#if d.counts.failed || d.held}<button type="button" class="btn ghost" onclick={retry}>Try again</button>{/if}
		</div>
		{#each d.verify ?? [] as v (v.key)}
			<ul class="dl-why" role="status">
				<li>
					{v.name} needs verifying again{d.verify_waiting ? `: ${d.verify_waiting} ${d.verify_waiting === 1 ? 'song waits' : 'songs wait'} for it` : ''}. The rest of the list goes on.
					<button type="button" class="btn dl-verify" disabled={verifying === v.key} onclick={() => verify(v.key, v.name)}>Verify</button>
				</li>
			</ul>
		{/each}
		{#if d.paused}
			<ul class="dl-why" role="status"><li>Saving is paused. The songs waiting stay on the list until you press Resume.</li></ul>
		{:else if d.held}
			<ul class="dl-why" role="status"><li>Saving waits: {d.held.why}. It tries again at {new Date(d.held.until_ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}, or now with Try again.</li></ul>
		{/if}
		{#if failed.length}
			<ul class="dl-why">
				{#each failed.slice(0, 3) as r (r.id)}<li><b>{r.title}</b> was not saved: {r.error ?? 'no reason was given'}.</li>{/each}
				{#if failed.length > 3}<li>And {failed.length - 3} more.</li>{/if}
			</ul>
		{/if}
		<div class="trk-list">
			<WindowRows items={rows} key={(r) => r.id}>
				{#snippet row(r, i)}
					<TrackRow item={items[i]} num={i + 1} album tag={status(r)} {pick} at={i} onplay={() => play(i)} extra={extra(r)} />
				{/snippet}
			</WindowRows>
		</div>
		{#if needle && !rows.length}<p class="s-hint">No download matches “{q.trim()}”.</p>{/if}
		{#if !needle && total > rows.length && rows.length >= shown}
			<button type="button" class="btn ghost hist-more" onclick={() => { shown += PAGE; void read(); }}>Show more</button>
		{/if}
	{:else}
		<p class="s-hint">Songs you save to this computer play with no connection. Save one from its menu, or all your likes or a playlist at once with the download button.</p>
	{/if}
	<p class="dl-where">
		<span>Saved in <b>{d.folder}</b></span>
		<button type="button" class="btn ghost" disabled={picking} onclick={change}>Change…</button>
	</p>
{/if}

<style>
	.dl-verify { margin-left: 10px; height: 30px; padding: 0 12px; vertical-align: middle; }
	.dl-why { margin: 0 0 12px; padding: 10px 14px; border-radius: 10px; background: var(--wp-field); color: var(--wp-text-2); font: 400 13px/1.45 var(--font-body); list-style: none; }
	.dl-why b { color: var(--wp-text); font-weight: 600; }
	.dl-where { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; margin: 18px 0 0; color: var(--wp-text-2); font: 400 13px/1.4 var(--font-body); }
	.dl-where b { color: var(--wp-text); font-weight: 600; word-break: break-all; }
	.hist-more { margin: 16px 8px 0 0; }
</style>
