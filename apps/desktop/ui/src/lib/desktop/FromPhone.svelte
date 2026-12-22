<!-- Settings › Library: songs downloaded on the phone, brought over USB (the core's `phone_transfer.rs`). Says how, which
     phone is plugged in and whether it has songs sent, and looks again on asking; a send waiting is chosen from on its
     own page (From your phone), unless every song is to come in as it comes. The taking itself shows in the corner card
     (`PhoneTransfer.svelte`). Not there on a Mac or Linux, where Stash can't read a phone plugged in. -->
<script lang="ts">
	import { goto } from '$app/navigation';
	import { onMount } from 'svelte';
	import * as core from '../core';
	import { songs } from '../ui/format';

	type Phone = { name: string; has_songs: boolean | null };
	type Now = {
		state: 'idle' | 'connected' | 'preparing' | 'ready' | 'taking' | 'stalled' | 'done' | 'stopped' | 'withdrawn' | 'cannot_save';
		phone: string | null;
		done: number;
		total: number;
		here: number;
		/** Every song is in, but the send's list is still on the phone (removed at a look: by itself while `trying_again`). */
		list_left: boolean;
		trying_again: boolean;
		folder: string | null;
		/** Stash's library is what can't keep the songs (on `drive`), not the downloads folder. */
		library: boolean;
		drive: string | null;
		/** Whether this computer can read a phone plugged into it. */
		cable: boolean;
		answered: number;
		phones: Phone[];
	};
	let now = $state<Now | null>(null);
	let looking = $state(false);
	/** Set when a look asked for here is done: the status line then says it looked. */
	let lookedAt = $state<number | null>(null);
	/** Every send comes in whole as it comes, without choosing. */
	let takeAll = $state<boolean | null>(null);

	async function ask() {
		try {
			now = await core.get<Now>('/api/phone');
		} catch {
			/* the core is not answering */
		}
	}

	onMount(() => {
		void ask();
		core.get<{ take_all: boolean }>('/api/settings/phone').then(
			(s) => (takeAll = s.take_all),
			() => {}
		);
		const timer = setInterval(ask, 2000);
		return () => clearInterval(timer);
	});

	async function setTakeAll(on: boolean) {
		const was = takeAll;
		takeAll = on;
		try {
			takeAll = (await core.post<{ take_all: boolean }>('/api/settings/phone', { take_all: on })).take_all;
		} catch {
			takeAll = was;
		}
	}

	/** Asks the core to look, and waits (up to 20 s) until it has. */
	async function look() {
		looking = true;
		lookedAt = null;
		try {
			const { asked } = await core.post<{ asked: number }>('/api/phone/look', {});
			const until = Date.now() + 20_000;
			while (Date.now() < until) {
				await new Promise((r) => setTimeout(r, 400));
				await ask();
				if ((now?.answered ?? 0) >= asked) break;
			}
			lookedAt = Date.now();
		} catch {
			/* the status line stays as it was */
		} finally {
			looking = false;
		}
	}

	const status = $derived.by(() => {
		if (!now) return '';
		if (now.state === 'taking') return `Taking ${songs(now.total)} from ${now.phone ?? 'your phone'}: ${now.done} done`;
		if (now.state === 'preparing') return `${now.phone ?? 'Your phone'} is getting songs ready…`;
		if (now.state === 'ready') return `${now.phone ?? 'Your phone'} has ${songs(now.total)} waiting${now.here ? ` (${now.here.toLocaleString()} on this computer already)` : ''}. Choose which come in.`;
		if (now.state === 'stalled') return `${now.phone ?? 'Your phone'} stopped sending. Asking it again…`;
		if (now.state === 'done' && now.list_left) {
			const from = now.phone ?? 'your phone';
			const allIn = now.total === 1 ? `The song from ${from} came in.` : `All ${now.total.toLocaleString()} songs from ${from} came in.`;
			return now.trying_again
				? `${allIn} Keep the phone plugged in: the computer finishes with it in a moment.`
				: `${allIn} Unplug the phone and plug it back in so the computer can finish with it.`;
		}
		if (now.state === 'stopped') return `Lost contact with ${now.phone ?? 'your phone'}. Unplug it and plug it back in, or in its USB notification choose No data transfer, then File transfer.`;
		if (now.state === 'cannot_save' && now.library)
			return `Songs from ${now.phone ?? 'your phone'} can't be kept in Stash's library. Free some space on ${now.drive ?? 'its drive'}, or check that drive, then plug the phone back in.`;
		if (now.state === 'cannot_save') return `Songs from ${now.phone ?? 'your phone'} can't be saved in ${now.folder ?? 'your downloads folder'}. Free some space or reconnect the drive, then plug the phone back in.`;
		const phone = now.phones[0];
		if (!phone) return 'No phone found. Plug it in, then choose File transfer in its USB notification.';
		if (phone.has_songs === null) return `${phone.name} is plugged in. Looking for songs…`;
		if (!phone.has_songs) return `${phone.name} is plugged in, but has no songs waiting. On the phone, tap Send to computer.`;
		return `${phone.name} has songs waiting.`;
	});
</script>

{#if now?.cable}
<div class="set-row">
	<div class="set-lab">
		<span class="set-name">Downloads from your phone</span>
		<span class="set-sub">Plug your phone in and choose File transfer. Then in Stash on the phone: Settings › Library &amp; Storage › Send to computer, and choose here which songs come in.</span>
		{#if status}<span class="set-sub" class:fp-new={lookedAt !== null} role="status">{lookedAt !== null && now?.state !== 'taking' ? 'Looked just now. ' : ''}{status}</span>{/if}
	</div>
	<div class="set-ctl">
		{#if now?.state === 'ready'}
			<button type="button" class="btn" onclick={() => void goto('/phone')}>Choose songs</button>
		{/if}
		<button type="button" class="btn ghost" aria-busy={looking} disabled={looking || now?.state === 'taking'} onclick={look}>{looking ? 'Looking…' : 'Look for my phone'}</button>
	</div>
</div>
{#if takeAll !== null}
	<div class="set-row">
		<div class="set-lab">
			<span class="set-name" id="fp-all">Take every song as it comes</span>
			<span class="set-sub">Skip choosing: everything the phone sends comes in, apart from songs on this computer already</span>
		</div>
		<button type="button" class="sw" role="switch" aria-checked={takeAll} aria-labelledby="fp-all" onclick={() => void setTakeAll(!takeAll)}><i></i></button>
	</div>
{/if}
{/if}

<style>
	.fp-new { color: var(--wp-text); }
</style>
