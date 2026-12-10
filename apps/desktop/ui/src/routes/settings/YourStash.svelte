<!--
	Settings › Your Stash (design 2026-11-28 D15; the picked mockup PcAccount; a port of the web player's YourStash.svelte): the
	first category, only in a build with Stash accounts and not on the listener's own files only.

	Signed in: who (the one place the Stash name is shown, with "N devices · all in sync" from the mirror), the devices (Sign out
	another; Rename this computer), the listening switch, and signing in (change password, recovery code, sign out everywhere),
	then delete account and the 4-month line. No "Show a code" (D16: a signed-in computer adds a phone by the phone signing in)
	and no "Between your devices" (the remote needs no switch on a computer).
	Signed out: the invitation, and under "Without an account" today's Link your phone (YourPhone.svelte). In an account's space
	by a phone's code: "Sign in to your Stash on this computer to finish", the name filled in.

	"Export my listening" and "Delete what Stash has" are not here yet: nothing is stored to export or delete until the listening
	record exists (phase A3).
-->
<script lang="ts">
	import { onMount, tick } from 'svelte';
	import { goOffline } from '../../lib/app';
	import * as core from '../../lib/core';
	import * as acct from '../../lib/account/account-client';
	import { listenerCovers, tiles, wall } from '../../lib/account/covers';
	import { M, took, tookMirror } from '../../lib/account/live.svelte';
	import { recoveryGroups } from '../../lib/account/names';
	import { passwordHint, passwordProblem } from '../../lib/account/password-rules';
	import { copyCode, printCode, saveCodeFile } from '../../lib/account/recovery-out';
	import { deviceLine, fineLine, heldWords, likesLead, OFFLINE, statusLine, syncLine } from '../../lib/account/words';
	import YourPhone from '../../lib/desktop/YourPhone.svelte';
	import Cover from '../../lib/ui/Cover.svelte';
	import { L, ui } from '../../lib/ui/state.svelte';

	let lv = $state<core.LinkView | null>(null);
	const av = $derived(ui.account);
	const ms = $derived(M.view);

	/** Which row is open (one at a time), and what it holds. */
	let open = $state<null | 'out' | 'password' | 'code' | 'everywhere' | 'delete'>(null);
	let removing = $state<core.LinkDevice | null>(null);
	/** This computer's row as a name field: its name is what the other devices see (sealed in its label). */
	let renaming = $state(false);
	let newName = $state('');
	let working = $state(false);
	let err = $state<string | null>(null);
	let password = $state('');
	/** A new recovery code on show, not registered until "I've saved it". `after`: it follows a "sign out everywhere"
	 *  (`hadCode`: the account had a code, which no longer works). */
	let shownCode = $state<{ code: string; after?: { hadCode: boolean } } | null>(null);
	let codeNote = $state<string | null>(null);

	const covers = $derived(listenerCovers({ likes: L.likes, history: L.history, playlists: L.playlists }));
	const four = $derived(tiles(covers, 4));
	const texture = $derived(tiles(covers, 6, 2));
	const joinWall = $derived(wall(covers, 4, 5, 6));

	async function readLink(again = false) {
		try {
			lv = await core.linkNow();
			if (again && lv.linked) lv = await core.linkRefresh();
		} catch {
			/* the core is not answering: as it was */
		}
	}
	async function readMirror() {
		try {
			tookMirror(await acct.mirror());
		} catch {
			/* as it was */
		}
	}

	onMount(() => {
		void readLink(true);
		void acct.view().then(
			(v) => {
				took(v);
				if (v.signedIn && !v.offline) void acct.refresh().then(took, () => {});
			},
			() => {}
		);
		void readMirror();
		// While the page is open: how the mirror does (a run, the question, the held unlikes), and the device list now and then.
		let n = 0;
		const t = setInterval(() => {
			void readMirror();
			if (++n % 6 === 0) void readLink();
		}, 5000);
		return () => clearInterval(t);
	});

	const devices = $derived(lv?.devices ?? []);
	const question = $derived(ms?.question ?? null);
	const line = $derived(syncLine({ linkProblem: lv?.problem, mirror: ms }));
	const status = $derived(statusLine(devices, line));
	const hint = $derived(passwordHint(password, av?.name ?? ''));
	const passwordBad = $derived(passwordProblem(password, av?.name ?? '') !== null);
	const say = (e: unknown) => (e instanceof Error && e.message ? e.message : 'Something went wrong. Try again.');

	/** The row just opened, scrolled into the window so its button shows. */
	async function reveal() {
		await tick();
		const still = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
		document.querySelector('.st [data-open]')?.scrollIntoView({ block: 'nearest', behavior: still ? 'auto' : 'smooth' });
	}
	async function show(row: typeof open) {
		open = open === row ? null : row;
		renaming = false;
		err = null;
		password = '';
		shownCode = null;
		codeNote = null;
		removing = null;
		if (open) void reveal();
		if (open === 'code') {
			try {
				shownCode = { code: await acct.makeRecoveryCode() };
			} catch (e) {
				err = say(e);
			}
			void reveal();
		}
	}
	/** Runs one action of the page: busy while it goes, its error under the row, a toast when it worked. */
	async function act(fn: () => Promise<void>, done?: string | (() => string)) {
		if (working) return;
		working = true;
		err = null;
		try {
			await fn();
			if (done) ui.toast(typeof done === 'string' ? done : done());
		} catch (e) {
			err = say(e);
		} finally {
			working = false;
		}
	}

	const toggleShare = () => act(async () => void took(await acct.setRecord(!av?.record?.on)));
	const signOut = () =>
		act(async () => {
			took(await acct.signOut());
			open = null;
			await readLink();
		}, 'Signed out of this computer. Your library is still here.');
	const changePassword = (e: SubmitEvent) => {
		e.preventDefault();
		if (passwordBad) return;
		void act(async () => {
			took(await acct.setPassword(password));
			open = null;
			password = '';
		}, 'Password changed.');
	};
	const saveNewCode = () => {
		const after = shownCode?.after;
		return act(
			async () => {
				if (!shownCode) return;
				took(await acct.saveRecovery());
				open = null;
				shownCode = null;
			},
			after && !after.hadCode ? 'Recovery code saved.' : 'Recovery code saved. The old one no longer works.'
		);
	};
	const cancelCode = () => {
		acct.discardDraft(); // the core lets go of the code it held for the screen
		void show(null);
	};
	const everywhere = (e: SubmitEvent) => {
		e.preventDefault();
		if (passwordBad) return;
		void act(async () => {
			const r = await acct.signOutEverywhere(password);
			took(r);
			password = '';
			await readLink();
			// The account has no recovery code now. A new one is shown, and registered only when the listener says they saved it.
			shownCode = { code: await acct.makeRecoveryCode(), after: { hadCode: r.hadCode } };
			void reveal();
		}, 'Signed out everywhere else. Your new password is set.').then(() => {
			// No answer came back: the reset may have landed. The space says so on the next read, which takes the new key up.
			if (ui.account?.unfinished) void readLink(true).then(() => acct.view().then(took));
		});
	};
	const deleteAccount = (e: SubmitEvent) => {
		e.preventDefault();
		if (!password) return;
		void act(async () => {
			took(await acct.deleteAccount(password));
			open = null;
			password = '';
			await readLink();
		}, 'Your Stash account is deleted. Your library is still here.');
	};
	function startRename(d: core.LinkDevice) {
		void show(null);
		newName = d.name;
		renaming = true;
	}
	async function saveName(e: SubmitEvent) {
		e.preventDefault();
		renaming = false;
		await act(async () => {
			lv = await acct.rename(newName);
			if (lv.problem) throw new Error(lv.problem);
		});
	}
	const removeDevice = () =>
		act(async () => {
			const d = removing;
			removing = null;
			if (!d) return;
			lv = await acct.removeDevice(d.id);
			// "Another device finishes signing it out": said, but it is signed out all the same.
			if (lv.problem && lv.devices.some((x) => x.id === d.id)) throw new Error(lv.problem);
			ui.toast(`Signed out ${d.name}`);
			void acct.sync().then(tookMirror, () => {});
		});
	const release = (send: boolean) => act(async () => void tookMirror(await acct.release(send)), send ? 'The unlikes went to your other devices.' : 'Your likes are kept.');
	const dismissNotice = async () => {
		try {
			lv = await acct.dismissNotice();
		} catch {
			/* as it was */
		}
	};

	async function copyShown() {
		if (!shownCode) return;
		codeNote = (await copyCode(shownCode.code)) ? 'Copied' : 'Couldn’t copy. Write it down instead.';
	}
	async function saveShown() {
		if (!shownCode) return;
		const said = await saveCodeFile();
		if (said) codeNote = said;
	}
</script>

{#snippet glyph(kind: 'web' | 'phone' | 'desktop' | 'add' | 'lock' | 'key' | 'out')}
	<span class="st-gl" aria-hidden="true">
		<svg viewBox="0 0 24 24">
			{#if kind === 'phone'}<rect x="7" y="2.5" width="10" height="19" rx="2.5"></rect><path d="M11 18.5h2"></path>
			{:else if kind === 'web'}<circle cx="12" cy="12" r="9"></circle><path d="M3 12h18M12 3c2.5 2.7 2.5 15.3 0 18M12 3c-2.5 2.7-2.5 15.3 0 18"></path>
			{:else if kind === 'desktop'}<rect x="3" y="4" width="18" height="13" rx="2"></rect><path d="M8 21h8M12 17v4"></path>
			{:else if kind === 'add'}<path d="M12 5v14M5 12h14"></path>
			{:else if kind === 'lock'}<rect x="5" y="11" width="14" height="9" rx="2.5"></rect><path d="M8 11V8a4 4 0 0 1 8 0v3"></path>
			{:else if kind === 'key'}<circle cx="8" cy="15" r="4"></circle><path d="M11 12l9-9M16 7l3 3"></path>
			{:else}<path d="M10 5H6a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h4M15 8l4 4-4 4M19 12H9"></path>{/if}
		</svg>
	</span>
{/snippet}

{#snippet codeCard(done: () => void, doneLabel: string, cancel: (() => void) | null)}
	{#if shownCode}
		<div class="set-na st-ask" data-open>
			<b>A new recovery code</b>
			{#if shownCode.after}
				<span>{shownCode.after.hadCode ? 'Your old recovery code no longer works. ' : ''}Keep this one somewhere safe. It gets you back in if you forget your password.</span>
			{:else}
				<span>Keep it somewhere safe. Your old code stops working once you save this one.</span>
			{/if}
			<div class="st-code" role="group" aria-label="Recovery code">{#each recoveryGroups(shownCode.code) as g, i (i)}<span>{g}</span>{/each}</div>
			<span class="chips">
				<button type="button" class="btn ghost" onclick={saveShown}>Save file</button>
				<button type="button" class="btn ghost" onclick={copyShown}>Copy</button>
				<button type="button" class="btn ghost" onclick={() => shownCode && printCode(av?.name ?? '', shownCode.code)}>Print</button>
			</span>
			<span role="status">{codeNote ?? ''}</span>
			{#if err}<span class="st-err" role="alert">{err}</span>{/if}
			<span class="chips">
				<button type="button" class="btn" disabled={working} onclick={done}>{doneLabel}</button>
				{#if cancel}<button type="button" class="btn ghost" disabled={working} onclick={cancel}>{shownCode.after ? 'Skip' : 'Cancel'}</button>{/if}
			</span>
		</div>
	{/if}
{/snippet}

{#snippet newPassword(id: string, label: string)}
	<label class="vh" for={id}>{label}</label>
	<!-- The Stash name rides along, out of sight, so a password manager files the new password under it. -->
	<input class="vh" type="text" autocomplete="username" value={av?.name ?? ''} readonly tabindex="-1" aria-hidden="true" />
	<input {id} class="dev-input st-pw" type="password" bind:value={password} autocomplete="new-password" placeholder={label} aria-describedby="{id}-say" />
	<span class="st-hint" class:good={hint.good} class:bad={hint.bad} id="{id}-say">{hint.text}</span>
{/snippet}

<div class="st">
	{#if !av || !lv}
		<div class="set-card"><div class="set-row"><span class="set-sub">Reading…</span></div></div>
	{:else if av.signedIn}
		{#if av.offline}
			<div class="set-card st-first"><div class="set-na st-ask" role="status"><b>{OFFLINE}</b><span>Your likes, playlists and history sync again when Stash is back online.</span><span class="chips"><button type="button" class="btn" onclick={() => void goOffline(false)}>Go back online</button></span></div></div>
		{/if}
		<div class="me-card">
			<div class="me-tex" aria-hidden="true">{#each texture as t, i (i)}<Cover artwork={t.artwork} seed={t.seed} min={200} class="me-t" eager />{/each}</div>
			<div class="me-veil" aria-hidden="true"></div>
			<div class="me-in">
				<span class="me-ring" aria-hidden="true">{#each four as t, i (i)}<Cover artwork={t.artwork} seed={t.seed} min={120} class="me-c" eager />{/each}</span>
				<div class="me-who">
					<div class="me-nm">{av.name}</div>
					<div class="me-st" class:warn={line !== 'all in sync'}>{status}</div>
				</div>
				<button type="button" class="me-pill" aria-expanded={open === 'out'} onclick={() => show('out')}>Sign out of this computer</button>
			</div>
		</div>
		{#if open === 'out'}
			<div class="set-card st-under">
				<div class="set-na st-ask" role="alertdialog" aria-labelledby="st-out-q" data-open>
					<b id="st-out-q">Sign out of this computer?</b>
					<span>Its library stays as it is. You need your password to sign in again{av.recovery ? '' : ', and this account has no recovery code'}.</span>
					{#if err}<span class="st-err" role="alert">{err}</span>{/if}
					<span class="chips"><button type="button" class="btn" disabled={working} onclick={signOut}>Sign out</button><button type="button" class="btn ghost" onclick={() => show(null)}>Cancel</button></span>
				</div>
			</div>
		{/if}

		{#if av.passwordChanged || av.stale || av.unfinished || question || ms?.heldRemovals || lv.notice}
			<div class="set-card st-under">
				{#if av.stale}
					<!-- The account moved to a key this computer doesn't hold (a "sign out everywhere" elsewhere, or one whose answer
					     was lost): it seals nothing with the old one, and a sign-in here takes the account's key. -->
					<div class="set-na st-ask" role="status">
						<b>Sign in again on this computer</b>
						<span>Your Stash has a new key that this computer doesn’t hold, so it can’t change your password or keep your devices in step. Signing in again fixes it, and nothing here is lost.</span>
						<span class="chips"><button type="button" class="btn" onclick={() => (ui.accountFlow = 'signin')}>Sign in</button></span>
					</div>
				{:else if av.unfinished}
					<div class="set-na st-ask" role="status">
						<b>“Sign out everywhere” may not have finished</b>
						<span>No answer came back from Stash. Do it again to be sure every other device is signed out.</span>
						<span class="chips"><button type="button" class="btn" onclick={() => show('everywhere')}>Do it again</button></span>
					</div>
				{/if}
				{#if av.passwordChanged}
					<div class="set-na" role="status">
						<b>Password changed on another device</b>
						<span>This computer stays signed in. If that wasn't you, sign out everywhere below and set a new one. <button type="button" class="lnk" onclick={() => void acct.dismissPasswordChanged().then(took, () => {})}>OK</button></span>
					</div>
				{/if}
				{#if question}
					<div class="set-na st-ask" role="status">
						<b>This computer has likes too</b>
						<span>{likesLead(question)}</span>
						<span class="chips"><button type="button" class="btn" onclick={() => (ui.accountFlow = 'likes')}>Choose</button></span>
					</div>
				{/if}
				{#if ms?.heldRemovals}
					<div class="set-na st-ask" role="status">
						<b>Unlikes waiting</b>
						<span>{heldWords(ms.heldRemovals)}</span>
						{#if err && !open}<span class="st-err" role="alert">{err}</span>{/if}
						<span class="chips"><button type="button" class="btn ghost" disabled={working} onclick={() => release(false)}>Keep the likes</button><button type="button" class="btn danger" disabled={working} onclick={() => release(true)}>Send the unlikes</button></span>
					</div>
				{/if}
				{#if lv.notice}
					<div class="set-na" role="status"><b>{lv.notice}</b><span><button type="button" class="lnk" onclick={dismissNotice}>OK</button></span></div>
				{/if}
			</div>
		{/if}

		<h3 class="set-h st-h" id="st-devices">Devices</h3>
		<div class="set-card">
			<ul class="dev-list" aria-label="Devices signed in to your Stash">
				{#each devices as d (d.id)}
					<li class="set-row">
						{#if d.me && renaming}
							<form class="dev-rename" onsubmit={saveName}>
								<label class="vh" for="st-dev-name">Name of this computer</label>
								<input id="st-dev-name" class="dev-input" bind:value={newName} maxlength="60" autocomplete="off" />
								<button type="submit" class="btn">Save</button>
								<button type="button" class="btn ghost" onclick={() => (renaming = false)}>Cancel</button>
							</form>
						{:else}
							<div class="st-lab">
								{@render glyph(d.type)}
								<span class="set-lab"><span class="set-name">{d.name}</span><span class="set-sub">{deviceLine(d)}</span></span>
							</div>
							<div class="set-ctl">
								{#if d.me}<span class="st-here">This computer</span><button type="button" class="btn ghost" disabled={lv.busy || working} onclick={() => startRename(d)}>Rename</button>
								{:else}<button type="button" class="btn ghost" disabled={lv.busy || working} onclick={() => { void show(null); removing = d; }}>Sign out</button>{/if}
							</div>
						{/if}
					</li>
					{#if removing?.id === d.id}
						<li class="set-na">
							<div class="dev-ask st-ask" role="alertdialog" aria-labelledby="st-rm-q">
								<b id="st-rm-q">Sign out {d.name}?</b>
								<span>It stops syncing at once. Its library stays as it is.</span>
								<span class="chips"><button type="button" class="btn" disabled={working} onclick={removeDevice}>Sign out</button><button type="button" class="btn ghost" onclick={() => (removing = null)}>Cancel</button></span>
							</div>
						</li>
					{/if}
				{/each}
				{#if err && !open && !ms?.heldRemovals}<li class="set-row"><span class="st-err" role="alert">{err}</span></li>{/if}
				<li class="set-row">
					<div class="st-lab">
						{@render glyph('add')}
						<span class="set-lab"><span class="set-name" id="st-add">Add a device</span><span class="set-sub">Sign in there with your Stash name and password. Up to 3 phones and 7 browsers or computers.</span></span>
					</div>
				</li>
			</ul>
		</div>

		<h3 class="set-h st-h">Your listening</h3>
		<div class="set-card">
			<div class="set-row">
				<div class="set-lab">
					<span class="set-name" id="st-share">Share my listening</span>
					<span class="set-sub">{av.record?.on ? 'On: for your history and recommendations' : 'Off: Stash can’t read what you play'}</span>
				</div>
				<div class="set-ctl"><button type="button" class="sw" role="switch" aria-checked={!!av.record?.on} aria-labelledby="st-share" disabled={working} onclick={toggleShare}><i></i></button></div>
			</div>
		</div>

		<h3 class="set-h st-h">Signing in</h3>
		<div class="set-card">
			<div class="set-row">
				<div class="st-lab">{@render glyph('lock')}<span class="set-lab"><span class="set-name" id="st-pw">Change password</span><span class="set-sub">Other devices stay signed in</span></span></div>
				<div class="set-ctl"><button type="button" class="btn ghost" aria-expanded={open === 'password'} onclick={() => show('password')}>Change</button></div>
			</div>
			{#if open === 'password'}
				<form class="set-na st-ask" onsubmit={changePassword} data-open>
					<b>A new password</b>
					<span>You don't need the old one: this computer is signed in.</span>
					{@render newPassword('st-new-pw', 'New password')}
					{#if err}<span class="st-err" role="alert">{err}</span>{/if}
					<span class="chips"><button type="submit" class="btn" disabled={working || passwordBad}>{working ? 'Saving…' : 'Save password'}</button><button type="button" class="btn ghost" onclick={() => show(null)}>Cancel</button></span>
				</form>
			{/if}
			<div class="set-row">
				<div class="st-lab">{@render glyph('key')}<span class="set-lab"><span class="set-name" id="st-rec">Recovery code</span><span class="set-sub">{av.recovery ? 'Saved. Make a new one any time.' : 'None yet. Make one in case you forget your password.'}</span></span></div>
				<div class="set-ctl"><button type="button" class="btn ghost" aria-expanded={open === 'code'} onclick={() => show('code')}>New code</button></div>
			</div>
			{#if open === 'code'}{@render codeCard(saveNewCode, working ? 'Saving…' : "I've saved it", cancelCode)}{/if}
			<div class="set-row">
				<div class="st-lab">{@render glyph('out')}<span class="set-lab"><span class="set-name" id="st-all">Sign out everywhere</span><span class="set-sub">If someone else knows your password</span></span></div>
				<div class="set-ctl"><button type="button" class="btn ghost" aria-expanded={open === 'everywhere'} onclick={() => show('everywhere')}>Sign out everywhere</button></div>
			</div>
			{#if open === 'everywhere'}
				{#if shownCode}
					{@render codeCard(saveNewCode, working ? 'Saving…' : "I've saved it", cancelCode)}
				{:else}
					<form class="set-na st-ask" onsubmit={everywhere} data-open>
						<b>Sign out every other device, and set a new password</b>
						<span>They stop syncing at once and their libraries stay. This computer stays signed in.{av.recovery ? ' Your recovery code stops working. You get a new one next.' : ''}</span>
						{@render newPassword('st-ev-pw', 'New password')}
						{#if err}<span class="st-err" role="alert">{err}</span>{/if}
						<span class="chips"><button type="submit" class="btn" disabled={working || passwordBad}>{working ? 'Signing out…' : 'Sign out everywhere'}</button><button type="button" class="btn ghost" onclick={() => show(null)}>Cancel</button></span>
					</form>
				{/if}
			{/if}
		</div>

		<div class="st-foot"><button type="button" class="st-del" aria-expanded={open === 'delete'} onclick={() => show('delete')}>Delete account</button></div>
		{#if open === 'delete'}
			<div class="set-card st-under">
				<form class="set-na st-ask" onsubmit={deleteAccount} data-open>
					<b>Delete your Stash account?</b>
					<span>Your online copy and your Stash name go for good, and every device is signed out. Each device keeps its own library.</span>
					<label class="vh" for="st-del-pw">Your password</label>
					<input class="vh" type="text" autocomplete="username" value={av.name ?? ''} readonly tabindex="-1" aria-hidden="true" />
					<input id="st-del-pw" class="dev-input st-pw" type="password" bind:value={password} autocomplete="current-password" placeholder="Your password" />
					{#if err}<span class="st-err" role="alert">{err}</span>{/if}
					<span class="chips"><button type="submit" class="btn danger" disabled={working || !password}>{working ? 'Deleting…' : 'Delete account'}</button><button type="button" class="btn ghost" onclick={() => show(null)}>Keep it</button></span>
				</form>
			</div>
		{/if}
		<p class="st-fine">{fineLine(av.expiresAt)}</p>
	{:else}
		{#if lv.notice}
			<div class="set-card st-first"><div class="set-na" role="status"><b>{lv.notice}</b><span>Your library is still here.{lv.noticeKind === 'deleted' ? '' : ' Sign in again to sync it.'} <button type="button" class="lnk" onclick={dismissNotice}>OK</button></span></div></div>
		{/if}
		{#if av.offline}
			<div class="set-card st-first"><div class="set-na st-ask" role="status"><b>{OFFLINE}</b><span class="chips"><button type="button" class="btn" onclick={() => void goOffline(false)}>Go back online</button></span></div></div>
		{/if}
		{#if av.spaceAccount}
			<!-- Added to an account's space by a phone's code: it mirrors already, but can't change the password or sign devices out
			     until it signs in here (D20). -->
			<div class="join">
				<div class="join-wall" aria-hidden="true">
					{#each joinWall as col, c (c)}<div class="join-col">{#each col as t, i (i)}<Cover artwork={t.artwork} seed={t.seed} min={200} class="join-t" />{/each}</div>{/each}
				</div>
				<div class="join-fade" aria-hidden="true"></div>
				<div class="join-in">
					<p class="join-h long">Sign in to your Stash on this computer to finish</p>
					<p class="join-p">Your phone added this computer to your Stash. It keeps your likes, playlists and history in step already. Sign in here to manage your devices and your password.</p>
					<div class="join-two">
						<button type="button" class="join-pill" disabled={av.offline} onclick={() => (ui.accountFlow = 'signin')}>Sign in</button>
					</div>
				</div>
			</div>
		{:else}
			<div class="join">
				<div class="join-wall" aria-hidden="true">
					{#each joinWall as col, c (c)}<div class="join-col">{#each col as t, i (i)}<Cover artwork={t.artwork} seed={t.seed} min={200} class="join-t" />{/each}</div>{/each}
				</div>
				<div class="join-fade" aria-hidden="true"></div>
				<div class="join-in">
					<p class="join-h">Your music.<br />Every device.</p>
					<p class="join-p">Sign in once. Your likes, playlists and history follow you to your phone, browser and computer.</p>
					<div class="join-two">
						<button type="button" class="join-pill" disabled={av.offline} onclick={() => (ui.accountFlow = 'create')}>Create your Stash</button>
						<button type="button" class="join-pill glass" disabled={av.offline} onclick={() => (ui.accountFlow = 'signin')}>I have an account</button>
					</div>
					<p class="join-note">Optional. Stash works the same without one.</p>
				</div>
			</div>
		{/if}
		<h3 class="set-h st-h">Without an account</h3>
		<YourPhone />
	{/if}
</div>

<style>
	/* Settings' own parts (settings.css) carry the page; what is here is the account's own: the card lit by the listener's
	   covers, the invitation, the device glyphs. The two cover cards are dark in both themes, like the sign-in. */
	/* The page's own width, not the window's: with the queue open, a 1280 px window leaves it about 400 px. */
	.st { container: st / inline-size; }
	.st-h { margin: 26px 4px 10px; }
	.st-under { margin-top: 10px; }
	.st-first { margin-bottom: 16px; }
	.st-lab { display: flex; align-items: center; gap: 14px; min-width: 0; flex: 1 1 220px; }
	.st-gl { flex: none; width: 36px; height: 36px; border-radius: 10px; background: var(--wp-hover); display: grid; place-items: center; color: var(--wp-text); }
	.st-gl svg { width: 18px; height: 18px; fill: none; stroke: currentColor; stroke-width: 1.9; stroke-linecap: round; stroke-linejoin: round; }
	.st-here { flex: none; height: 26px; padding: 0 10px; border-radius: 13px; background: color-mix(in srgb, #4ade80 14%, transparent); color: color-mix(in srgb, #4ade80 70%, var(--wp-text)); font: 600 12px/26px var(--font-body); white-space: nowrap; }
	.st-ask { gap: 10px; justify-items: start; }
	.st-ask .chips { margin-top: 2px; }
	.st-err { color: var(--red) !important; font: 600 13px/1.4 var(--font-body); }
	.st-pw { flex: none; width: min(100%, 360px); }
	.st-hint { font: 400 13px/1.4 var(--font-body); color: var(--wp-text-2); }
	.st-hint.good { color: color-mix(in srgb, #4ade80 70%, var(--wp-text)); }
	.st-hint.bad { color: var(--red); }
	.st-code { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; width: min(100%, 360px); }
	.st-code span { height: 44px; border-radius: 10px; border: 1px solid var(--wp-line-2); background: var(--wp-field); display: grid; place-items: center; font: 600 17px/1 ui-monospace, 'Cascadia Mono', Consolas, monospace; letter-spacing: 2px; color: var(--wp-text); max-width: none; user-select: all; }
	.st-foot { display: flex; align-items: center; gap: 16px; margin-top: 22px; }
	.st-del { height: 36px; padding: 0 4px; color: var(--red); font: 600 13px/1 var(--font-body); border-radius: 8px; }
	.st-fine { margin: 12px 4px 0; font: 400 13px/1.5 var(--font-body); color: var(--wp-text-2); max-width: 62ch; }
	.dev-list { display: grid; margin: 0; padding: 0; list-style: none; }
	.dev-list > li + li { border-top: 1px solid var(--wp-line); }
	.dev-ask { display: grid; }

	/* who is signed in, lit by their own covers */
	.me-card { position: relative; border-radius: 20px; overflow: hidden; border: 1px solid rgb(255 255 255 / .14); background: #101018; color: #fff; }
	.me-tex { position: absolute; inset: -40px; display: grid; grid-template-columns: repeat(3, 1fr); filter: blur(38px) saturate(1.7); opacity: .6; }
	.me-tex :global(.me-t) { display: block; width: 100%; height: 100%; object-fit: cover; }
	.me-veil { position: absolute; inset: 0; background: linear-gradient(100deg, rgb(8 8 14 / .55) 0%, rgb(8 8 14 / .72) 55%, rgb(8 8 14 / .88) 100%); }
	.me-in { position: relative; display: flex; align-items: center; gap: 20px; padding: 22px 24px; }
	.me-ring { flex: none; width: 76px; height: 76px; border-radius: 50%; overflow: hidden; display: grid; grid-template-columns: 1fr 1fr; grid-template-rows: 1fr 1fr; box-shadow: 0 0 0 2px rgb(255 255 255 / .92), 0 12px 30px rgb(0 0 0 / .6); }
	.me-ring :global(.me-c) { display: block; width: 100%; height: 100%; min-width: 0; min-height: 0; object-fit: cover; }
	.me-who { flex: 1 1 0; min-width: 0; }
	.me-nm { font: 700 28px/1.1 var(--font-display); letter-spacing: -.5px; overflow-wrap: anywhere; }
	.me-st { display: flex; align-items: center; gap: 8px; margin-top: 7px; color: #c9c9da; font-size: 14px; line-height: 1.4; }
	.me-st::before { content: ''; flex: none; width: 8px; height: 8px; border-radius: 50%; background: #4ade80; }
	.me-st.warn::before { background: #fcd34d; }
	.me-pill { margin-left: auto; flex: none; height: 40px; padding: 0 18px; border-radius: 20px; border: 1px solid rgb(255 255 255 / .3); background: rgb(255 255 255 / .08); color: #fff; font: 600 14px/1 var(--font-body); white-space: nowrap; }
	.me-pill:focus-visible, .join-pill:focus-visible { outline: 2px solid #fff; outline-offset: 3px; }

	/* signed out: the invitation, with the wall running off the card */
	.join { position: relative; min-height: 286px; display: flex; border-radius: 20px; overflow: hidden; border: 1px solid rgb(255 255 255 / .14); background: #06060c; color: #fff; }
	.join-wall { position: absolute; right: -60px; top: -110px; width: 520px; height: 560px; display: flex; gap: 10px; transform: rotate(-7deg); }
	.join-col { flex: 1 1 0; display: flex; flex-direction: column; gap: 10px; animation: join-drift 46s ease-in-out infinite alternate; }
	.join-col:nth-child(2n) { margin-top: -58px; animation-direction: alternate-reverse; }
	.join-col:nth-child(3n) { margin-top: -26px; animation-duration: 58s; }
	.join-wall :global(.join-t) { display: block; flex: none; width: 100%; aspect-ratio: 1; border-radius: 12px; object-fit: cover; box-shadow: 0 6px 18px rgb(0 0 0 / .45); }
	@keyframes join-drift { from { transform: translateY(0); } to { transform: translateY(-36px); } }
	.join-fade { position: absolute; inset: 0; background: linear-gradient(90deg, #06060c 0%, #06060c 40%, rgb(6 6 12 / .72) 56%, rgb(6 6 12 / .12) 84%, rgb(6 6 12 / .3) 100%); }
	.join-in { position: relative; width: min(440px, 100%); padding: 26px 28px; display: flex; flex-direction: column; justify-content: center; gap: 10px; }
	.join-h { margin: 0; font: 700 32px/1.08 var(--font-display); letter-spacing: -.7px; color: #fff; }
	.join-h.long { font-size: 26px; letter-spacing: -.4px; }
	.join-p { margin: 0; max-width: 344px; color: #b4b4c8; font: 400 15px/1.5 var(--font-body); }
	.join-two { display: flex; flex-wrap: wrap; gap: 10px; margin-top: 8px; }
	.join-pill { flex: none; height: 46px; padding: 0 22px; border-radius: 23px; background: #fff; color: #0b0b12; font: 700 15px/1 var(--font-display); white-space: nowrap; }
	.join-pill.glass { background: rgb(255 255 255 / .1); color: #fff; border: 1px solid rgb(255 255 255 / .22); }
	.join-pill:disabled { opacity: .45; }
	.join-note { margin: 0; color: #8e8ea6; font: 400 13px/1.45 var(--font-body); }

	/* a narrow page: the card's parts stack, and the wall sits behind the words */
	@container st (max-width: 560px) {
		.me-in { flex-wrap: wrap; gap: 14px 16px; padding: 18px; }
		.me-ring { width: 60px; height: 60px; }
		.me-nm { font-size: 24px; }
		.me-pill { margin-left: 0; width: 100%; }
		.join-wall { right: -150px; opacity: .55; }
		.join-fade { background: linear-gradient(90deg, #06060c 0%, rgb(6 6 12 / .86) 46%, rgb(6 6 12 / .5) 100%); }
		.join-in { width: 100%; padding: 24px 20px; }
		.join-pill { flex: 1 1 100%; }
		.join-h { font-size: 28px; }
		.join-h.long { font-size: 22px; }
		.st-lab { align-items: flex-start; }
	}
	@container st (max-width: 380px) {
		.me-nm { font-size: 20px; letter-spacing: -.3px; }
	}
	@media (prefers-reduced-motion: reduce) { .join-col { animation: none; } }
</style>
