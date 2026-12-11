<!-- A pasted Spotify, YouTube Music or Tidal link on the Search page: what the link is (read by the core), its first songs,
     and the two things to do with it: add it to the library, or add it and download its songs. A Tidal link has no panel:
     it opens the album's own page (in place of this one, so Back does not return to the link). -->
<script lang="ts">
	import { goto } from '$app/navigation';
	import { library } from '../app';
	import { readLink, type LinkRead } from '../core';
	import { albumHref } from '../identity';
	import { openedHref, tidalLinkKind } from './link-open';
	import Cover from '../ui/Cover.svelte';
	import Icon from '../ui/Icon.svelte';
	import { ui } from '../ui/state.svelte';

	/** `auto`: the link arrived whole (pasted, Enter, the Links field), so a Tidal link opens at once; a typed one waits. */
	let { text, auto = false }: { text: string; auto?: boolean } = $props();
	const waiting = $derived(!auto ? tidalLinkKind(text) : null);

	let read = $state.raw<LinkRead | null>(null);
	let trouble = $state('');
	let loading = $state(false);
	let busy = $state<'add' | 'download' | null>(null);
	let opening = $state(false);
	const SHOW = 8;

	/** Opens the Tidal link's album now (the button, or Enter in the box). */
	function openNow() {
		if (opening) return;
		opening = true;
		readLink(text).then(
			(r) => {
				opening = false;
				if (r.kind === 'open') void goto(openedHref(albumHref({ sourceId: r.source, id: r.album }), r.track), { replaceState: true });
			},
			(e) => {
				opening = false;
				ui.toast(e instanceof Error && e.message ? sentence(e.message) : 'That link could not be opened.');
			}
		);
	}

	$effect(() => {
		const link = text;
		if (!auto && tidalLinkKind(link)) {
			// A typed link may not be whole yet: nothing is asked of Tidal until it is opened.
			read = null;
			trouble = '';
			loading = false;
			return;
		}
		let stopped = false;
		read = null;
		trouble = '';
		loading = true;
		readLink(link).then(
			(r) => {
				if (stopped) return;
				if (r.kind === 'open') {
					void goto(openedHref(albumHref({ sourceId: r.source, id: r.album }), r.track), { replaceState: true });
					return;
				}
				read = r;
				loading = false;
			},
			(e) => {
				if (stopped) return;
				trouble = e instanceof Error && e.message ? e.message : 'That link could not be read.';
				loading = false;
			}
		);
		return () => {
			stopped = true;
		};
	});

	const kind = $derived(read ? { playlist: 'Playlist', album: 'Album', song: 'Song' }[read.kind] : '');
	const count = (n: number) => `${n} ${n === 1 ? 'song' : 'songs'}`;
	const sentence = (t: string) => (/[.!?]$/.test(t) ? t : `${t}.`);

	async function add(download: boolean) {
		if (!read || busy) return;
		busy = download ? 'download' : 'add';
		try {
			const done = await library.addLink(text, download);
			const what = done.playlist ? `“${done.name}”` : count(done.songs);
			ui.toast(download ? `Added ${what}: downloading ${count(done.queued)}` : `Added ${what} to your library`);
			if (done.playlist) await goto(`/playlist/${done.playlist}`);
		} catch (e) {
			ui.toast(e instanceof Error && e.message ? sentence(e.message) : 'That link could not be added.');
		} finally {
			busy = null;
		}
	}
</script>

{#if waiting}
	<div class="lk-wait" role="status">
		<span class="rs-txt"><b>Tidal {waiting} link</b><i>Press Enter to open</i></span>
		<button type="button" class="btn" disabled={opening} onclick={openNow}><Icon name="link" />{opening ? 'Opening' : 'Open'}</button>
	</div>
{:else if loading}
	<p class="s-hint" role="status">Reading the link</p>
{:else if trouble}
	<p class="s-hint" role="status">{sentence(trouble)}</p>
{:else if read}
	<section class="lk" aria-label="{kind} from {read.service}">
		<div class="lk-head">
			<span class="lk-cv"><Cover artwork={read.cover ? [{ url: read.cover }] : []} seed={read.name} min={200} class="cv" /></span>
			<div class="lk-what">
				<span class="top-kind">{kind} · {read.service}</span>
				<h2 class="lk-name">{read.name}</h2>
				<p class="lk-by">{[read.byline, read.kind === 'song' ? null : count(read.songs.length)].filter(Boolean).join(' · ')}</p>
				{#if read.partial}
					<p class="lk-note">Spotify shows only a playlist's first {read.songs.length} songs without a login: these are the ones added.</p>
				{/if}
				<div class="lk-acts">
					<button type="button" class="btn" disabled={!!busy} onclick={() => add(true)}>
						<Icon name="download" />{busy === 'download' ? 'Adding' : read.kind === 'song' ? 'Add and download' : 'Add and download all'}
					</button>
					<button type="button" class="btn ghost" disabled={!!busy} onclick={() => add(false)}>
						<Icon name="library_add" />{busy === 'add' ? 'Adding' : 'Add to library'}
					</button>
				</div>
			</div>
		</div>
		{#if read.kind !== 'song'}
			<ol class="lk-songs">
				{#each read.songs.slice(0, SHOW) as s, i (i)}
					<li><span class="lk-n">{i + 1}</span><span class="rs-txt"><b>{s.title}</b><i>{s.artist}</i></span></li>
				{/each}
			</ol>
			{#if read.songs.length > SHOW}<p class="s-hint">and {read.songs.length - SHOW} more {read.songs.length - SHOW === 1 ? 'song' : 'songs'}</p>{/if}
		{/if}
	</section>
{/if}

<style>
	.lk-wait { display: flex; align-items: center; justify-content: space-between; gap: 16px; max-width: 720px; padding: 8px; }
	.lk { max-width: 720px; }
	.lk-head { display: flex; gap: 20px; align-items: flex-end; margin: 8px 0 16px; }
	.lk-cv { flex: none; width: 168px; height: 168px; overflow: clip; border-radius: 12px; background: var(--wp-hover); }
	.lk-cv :global(.cv) { width: 100%; height: 100%; }
	.lk-what { display: grid; gap: 4px; min-width: 0; }
	.lk-name { margin: 0; font: 700 28px/1.15 var(--font-display); letter-spacing: -.01em; overflow-wrap: anywhere; }
	.lk-by { margin: 0; font: 400 14px/1.4 var(--font-body); color: var(--wp-text-2); }
	.lk-note { margin: 4px 0 0; font: 400 13px/1.4 var(--font-body); color: var(--wp-text-2); max-width: 52ch; }
	.lk-acts { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 12px; }
	.lk-songs { display: grid; margin: 0; padding: 0; list-style: none; }
	.lk-songs li { display: flex; align-items: center; gap: 12px; padding: 6px 8px; border-radius: 10px; }
	.lk-n { flex: none; width: 24px; text-align: right; font: 400 13px/1 var(--font-body); color: var(--wp-text-2); font-variant-numeric: tabular-nums; }
	@container main (max-width: 559.98px) {
		.lk-head { flex-direction: column; align-items: flex-start; }
	}
</style>
