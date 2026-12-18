<!-- Post to Community: the picker ("What are you digging?": your playlists and mixes, then recent songs, or what you search for) and
     the confirm step every way in leads to (what goes up, under which name, the posts left), with Join in between where this computer
     hasn't joined. The app's CommunityPicker and PostConfirmSheet, in the command palette's and the delete question's boxes. Escape or a
     click outside closes it, but not while a post is on its way. composer.svelte.ts holds the state. -->
<script lang="ts">
	import { onMount, tick, untrack } from 'svelte';
	import { goto } from '$app/navigation';
	import { itemOfRow, tubeItem } from '../app';
	import * as core from '../core';
	import { M } from '../desktop/mixes.svelte';
	import type { LibraryItem } from '../identity';
	import Cover from '../ui/Cover.svelte';
	import Icon from '../ui/Icon.svelte';
	import Tile from '../ui/Tile.svelte';
	import { songs } from '../ui/format';
	import { L } from '../ui/state.svelte';
	import { communityMessage, CommunityProblem } from './client';
	import JoinCommunity from './JoinCommunity.svelte';
	import { communityState } from './live.svelte';
	import PostCover from './PostCover.svelte';
	import { draftLine, frozenNote, limitsLine, pickLists, recentSongs, type Draft, type PickList } from './post-draft';
	import { composer, playlistKind, type PostTarget } from './posting.svelte';
	import { MAX_NAME } from './rules';

	const step = $derived(composer.step);
	let box = $state<HTMLElement>();
	const before = document.activeElement as HTMLElement | null;

	onMount(() => () => {
		// Focus goes back where it was, unless a page took over.
		void tick().then(() => {
			if (before?.isConnected && document.activeElement === document.body) before.focus();
		});
	});

	// Each step takes the keyboard as it shows: the picker's search, the name when it is asked for, else the dialog itself (never Post: a
	// held Enter from the menu would press it).
	$effect(() => {
		void step.at;
		untrack(() => void tick().then(() => (box?.querySelector<HTMLElement>('[data-first]') ?? box)?.focus()));
	});

	function key(e: KeyboardEvent) {
		e.stopPropagation(); // while it is open the keys are the dialog's
		if (e.key === 'Escape') {
			e.preventDefault();
			composer.close();
		} else if (e.key === 'Tab') {
			const all = [...(box?.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled)') ?? [])];
			const first = all[0];
			const last = all.at(-1);
			const now = document.activeElement;
			if (!first || !last) e.preventDefault();
			else if (e.shiftKey && (now === first || now === box)) (e.preventDefault(), last.focus());
			else if (!e.shiftKey && now === last) (e.preventDefault(), first.focus());
		}
	}

	// ------------------------------------------------------------------------------------------------ the picker
	type Row = { id: string; group: string; name: string; sub: string; target: PostTarget; list?: PickList; song?: LibraryItem };
	let q = $state('');
	let found = $state.raw<LibraryItem[] | null>(null);
	let failed = $state(false);
	let active = $state(0);
	let listEl = $state<HTMLElement>();

	const lists = $derived<PickList[]>([
		...L.playlists.map((p): PickList => ({ kind: playlistKind(p), id: p.id, name: p.name, items: p.items, cover: p.cover })),
		...M.list.map((m): PickList => ({ kind: 'mix', id: `mix:${m.id}`, name: m.title, items: m.songs.map(tubeItem) }))
	]);
	const typed = $derived(q.trim());
	const rows = $derived.by((): Row[] => {
		const out = pickLists(lists, typed).map(
			(l): Row => ({
				id: `l:${l.id}`,
				group: 'Playlists & mixes',
				name: l.name,
				sub: `${l.kind === 'mix' ? 'Mix' : 'Playlist'} · ${songs(l.items.length)}`,
				target: l.id.startsWith('mix:') ? { kind: 'mix', id: l.id.slice(4) } : { kind: 'playlist', id: l.id },
				list: l
			})
		);
		const some = typed ? (found ?? []) : recentSongs(L.history);
		for (const [i, s] of some.entries()) out.push({ id: `s:${i}:${s.key}`, group: typed ? 'Songs' : 'Recent songs', name: s.title, sub: `Song · ${s.artist}`, target: { kind: 'song', item: s }, song: s });
		return out;
	});

	// The library is asked a moment after typing stops; an answer to older words is dropped.
	$effect(() => {
		const words = typed;
		failed = false;
		active = 0;
		found = null;
		if (!words) return;
		const asking = new AbortController();
		const timer = setTimeout(() => {
			core.searchLibrary(words, 30, asking.signal).then(
				(r) => (found = r.rows.map(itemOfRow)),
				() => {
					if (!asking.signal.aborted) failed = true;
				}
			);
		}, 120);
		return () => {
			clearTimeout(timer);
			asking.abort();
		};
	});
	$effect(() => {
		listEl?.querySelector<HTMLElement>(`[data-i="${active}"]`)?.scrollIntoView({ block: 'nearest' });
	});
	const choose = (r: Row | undefined) => {
		if (r) void composer.post(r.target, 'pick');
	};
	function pickKey(e: KeyboardEvent) {
		const n = rows.length;
		if ((e.key === 'ArrowDown' || e.key === 'ArrowUp') && n) {
			e.preventDefault();
			active = (active + (e.key === 'ArrowDown' ? 1 : n - 1)) % n;
		} else if (e.key === 'Enter' && !e.repeat && !e.isComposing) {
			e.preventDefault();
			choose(rows[active]);
		}
	}

	// ------------------------------------------------------------------------------------------------ the confirm step
	/** The name being typed; null while the kept one is used. */
	let typedName = $state<string | null>(null);
	const asking = $derived(!composer.name || typedName !== null);
	function changeName() {
		typedName = composer.name;
		void tick().then(() => box?.querySelector<HTMLInputElement>('#pc-name')?.select());
	}
	async function joined() {
		await communityState.ready();
		composer.joined();
	}
	function send(e: SubmitEvent) {
		e.preventDefault();
		if (composer.posting) return;
		// The buttons go quiet while it is sent: the dialog keeps the keyboard, so Escape and Space stay its own.
		if (!(document.activeElement instanceof HTMLInputElement)) box?.focus();
		void composer.send(typedName ?? composer.name);
	}
	function myPosts() {
		composer.close();
		void goto('/community?tab=mine');
	}
</script>

{#snippet what(d: Draft, name: string)}
	<div class="pc-what">
		<span class="pc-cv"><PostCover post={{ kind: d.kind, title: d.title, covers: d.covers, art: d.covers[0] }} min={96} /></span>
		<span class="pc-t"><b dir="auto">{d.title}</b><i dir="auto">{draftLine(d, name)}</i></span>
	</div>
{/snippet}

<!-- svelte-ignore a11y_click_events_have_key_events -->
<div class="pc-veil" role="presentation" onclick={() => composer.close()}></div>
{#if step.at === 'pick'}
	<div class="pp" role="dialog" aria-modal="true" aria-labelledby="pp-h" aria-describedby="pp-d" tabindex="-1" bind:this={box} onkeydown={key}>
		<div class="pp-top">
			<div>
				<h2 id="pp-h">What are you digging?</h2>
				<p id="pp-d">Your playlists and mixes, then recent songs</p>
			</div>
			<button type="button" class="act-ib" aria-label="Close" title="Close" onclick={() => composer.close()}><Icon name="close" /></button>
		</div>
		<label class="pp-q">
			<Icon name="search" />
			<input data-first type="text" bind:value={q} onkeydown={pickKey} role="combobox" aria-expanded="true" aria-controls="pp-list" aria-activedescendant={rows.length ? `pp-${active}` : undefined} aria-autocomplete="list" aria-label="Search your library" placeholder="Search your library" maxlength="100" spellcheck="false" autocomplete="off" />
		</label>
		<ul class="pp-list" id="pp-list" role="listbox" aria-label="Post to Community" bind:this={listEl}>
			{#each rows as r, i (r.id)}
				{#if i === 0 || rows[i - 1]!.group !== r.group}<li class="caps pp-g" role="presentation">{r.group}</li>{/if}
				<!-- The search box moves through the rows with the arrow keys (a combobox); a click chooses too. -->
				<!-- svelte-ignore a11y_click_events_have_key_events -->
				<li id="pp-{i}" data-i={i} role="option" aria-selected={i === active} class="pp-o" class:on={i === active} onmousemove={() => (active = i)} onclick={() => choose(r)}>
					<span class="pp-cv">{#if r.list}<Tile items={r.list.items} cover={r.list.cover} seed={r.name} />{:else}<Cover artwork={r.song?.artwork} seed={r.name} min={80} />{/if}</span>
					<span class="pc-t"><b dir="auto">{r.name}</b><i dir="auto">{r.sub}</i></span>
				</li>
			{/each}
			{#if typed && failed}
				<li class="pp-none" role="presentation">Couldn’t search your songs. Try again.</li>
			{:else if typed && found && !rows.length}
				<li class="pp-none" role="presentation">Nothing for “{typed}”.</li>
			{:else if !typed && !rows.length}
				<li class="pp-none" role="presentation">{L.loaded ? 'Nothing to post yet. Play a song or make a playlist first.' : 'Loading…'}</li>
			{/if}
		</ul>
	</div>
{:else if step.at !== 'closed'}
	<div class="pc" role="dialog" aria-modal="true" aria-labelledby="pc-h" aria-describedby="pc-d" aria-busy={step.at === 'loading' || composer.posting} tabindex="-1" bind:this={box} onkeydown={key}>
		<h2 id="pc-h">Post to Community</h2>
		{#if step.at === 'loading'}
			<p class="pc-d" id="pc-d" role="status">Getting it ready…</p>
			<div class="pc-b"><button type="button" class="btn ghost" onclick={() => composer.close()}>Cancel</button></div>
		{:else if step.at === 'problem'}
			<p class="pc-d" id="pc-d" role="alert">{step.message}</p>
			<div class="pc-b"><button type="button" class="btn" onclick={() => composer.close()}>OK</button></div>
		{:else if step.at === 'join'}
			<div id="pc-d">{@render what(step.draft, '')}</div>
			<div class="pc-join"><JoinCommunity lead="Join Community to post it." onjoin={() => void joined()} /></div>
			<div class="pc-b"><button type="button" class="btn ghost" onclick={() => composer.close()}>Cancel</button></div>
		{:else}
			<form class="pc-f" onsubmit={send}>
				<div id="pc-d" class="pc-f">
					{@render what(step.draft, asking ? '' : composer.name)}
					{#if !asking}<button type="button" class="lnk pc-chg" disabled={composer.posting} onclick={changeName}>Change name</button>{/if}
					{#if asking}
						<label class="pc-n" for="pc-name">Show my name as
							<input id="pc-name" data-first type="text" value={typedName ?? ''} oninput={(e) => (typedName = e.currentTarget.value)} maxlength={MAX_NAME} autocomplete="nickname" placeholder="Your name" readonly={composer.posting} />
						</label>
					{/if}
					<p class="pc-d">{frozenNote(step.draft)}</p>
				</div>
				{#if composer.me?.blocked}
					<p class="pc-e" role="alert">{communityMessage(new CommunityProblem('blocked'))}</p>
				{:else if composer.me}
					<p class="pc-l">{limitsLine(composer.me)}</p>
				{/if}
				{#if composer.error}
					<p class="pc-e" role="alert">{composer.error}{#if composer.seeMyPosts}{' '}<button type="button" class="lnk" onclick={myPosts}>See my posts</button>{/if}</p>
				{/if}
				<div class="pc-b">
					<button type="button" class="btn ghost" disabled={composer.posting} onclick={() => composer.close()}>Cancel</button>
					<button type="submit" class="btn" disabled={composer.posting || composer.me?.blocked} aria-busy={composer.posting}>{composer.posting ? 'Posting…' : 'Post'}</button>
				</div>
			</form>
		{/if}
	</div>
{/if}

<style>
	.pc-veil { position: fixed; inset: 0; z-index: 80; background: rgb(0 0 0 / .36); }
	.pp, .pc { position: fixed; z-index: 81; left: 50%; transform: translateX(-50%); background: var(--wp-main); border: 1px solid var(--wp-line-2); color: var(--wp-text); outline: none; }
	.pp { top: 12vh; display: flex; flex-direction: column; width: min(560px, calc(100vw - 32px)); height: min(640px, 76vh); border-radius: 14px; box-shadow: var(--shadow-card); overflow: hidden; }
	.pc { top: 16vh; display: grid; gap: 14px; width: min(460px, calc(100vw - 32px)); max-height: 78vh; overflow-y: auto; padding: 22px; border-radius: 16px; box-shadow: 0 24px 64px rgb(0 0 0 / .28); }
	@media (prefers-reduced-motion: no-preference) { .pp, .pc { animation: pc-in 140ms var(--ease-out-expo, ease-out) both; } }
	@keyframes pc-in { from { opacity: 0; translate: 0 6px; } }
	h2 { margin: 0; font: 600 19px/1.3 var(--font-display, var(--font-body)); }
	.pp-top { display: flex; align-items: flex-start; justify-content: space-between; gap: 12px; padding: 18px 12px 12px 20px; }
	.pp-top p { margin: 2px 0 0; color: var(--wp-text-2); font: 400 13px/1.4 var(--font-body); }
	.pp-q { display: flex; align-items: center; gap: 10px; flex: none; height: 48px; padding: 0 20px; border-block: 1px solid var(--wp-line); color: var(--wp-text-2); }
	.pp-q :global(.ic) { width: 20px; height: 20px; flex: none; }
	.pp-q input { flex: 1; min-width: 0; height: 100%; border: 0; background: none; color: var(--wp-text); font: 400 15px/1 var(--font-body); outline: none; }
	.pp-list { flex: 1; min-height: 0; overflow-y: auto; margin: 0; padding: 8px 10px 12px; list-style: none; }
	.pp-g { margin: 12px 10px 4px; }
	.pp-g:first-child { margin-top: 4px; }
	.pp-o { display: flex; align-items: center; gap: 12px; padding: 6px 10px; border-radius: 10px; cursor: pointer; }
	.pp-o.on { background: var(--wp-hover); }
	.pp-cv, .pc-cv { display: block; flex: none; width: 44px; height: 44px; border-radius: 6px; overflow: hidden; }
	.pc-cv { width: 56px; height: 56px; border-radius: 8px; }
	.pp-cv :global(.tile), .pp-cv > :global(.cv), .pc-cv :global(.tile) { width: 100%; height: 100%; }
	.pp-none { padding: 14px 10px; color: var(--wp-text-2); font: 400 14px/1.4 var(--font-body); }
	.pc-t { display: grid; gap: 2px; min-width: 0; }
	.pc-t b, .pc-t i { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
	.pc-t b { font: 600 14px/1.35 var(--font-body); }
	.pc-t i { color: var(--wp-text-2); font: 400 12.5px/1.35 var(--font-body); }
	.pc-f { display: grid; gap: 14px; }
	.pc-what { display: flex; align-items: center; gap: 12px; }
	.pc-what .pc-t b { font-size: 16px; }
	.pc-chg { justify-self: start; margin: -8px 0 0 68px; font: 500 12.5px/1.4 var(--font-body); }
	.pc-n { display: grid; gap: 6px; font: 600 13px/1.3 var(--font-body); }
	.pc-n input { height: 40px; padding: 0 12px; border-radius: 10px; background: var(--wp-field); border: 1px solid var(--wp-line-2); color: var(--wp-text); font: 500 14px/1 var(--font-body); }
	.pc-d { margin: 0; color: var(--wp-text-2); font: 400 14px/1.5 var(--font-body); }
	.pc-l { margin: 0; color: var(--acc-text); font: 500 13px/1.4 var(--font-body); }
	.pc-e { margin: 0; color: #d84343; font: 500 14px/1.45 var(--font-body); }
	.pc-join { padding: 0 0 8px; }
	.pc-b { display: flex; justify-content: flex-end; gap: 8px; margin-top: 2px; }
	.pc .btn { user-select: none; }
	.pc .btn:disabled { opacity: .6; cursor: default; }
</style>
