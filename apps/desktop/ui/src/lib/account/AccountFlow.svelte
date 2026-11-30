<!--
	Signing in to Stash on this computer, and making an account (design 2026-11-28 D15; the picked mockup PcFull: sign-in takes
	the whole window, the listener's covers on the left, the steps on the right, "Not now" to go back; in a narrow window, the
	phone's own layout). A port of the web player's AccountFlow.svelte: the steps talk to the core (account-client.ts), which
	holds every key; the window only shows and asks.

	Create: name → password → the listening choice (two pictures, nothing preselected) → the recovery code → "You're in".
	Sign in: name and password (or the recovery code, which then asks for a new password) → linked the old way, a confirm first
	(D17) → opening → the likes question, only when this computer holds likes the account lacks → "Welcome back".

	The Stash name is shown here and on the account page, never anywhere else. Each step's main button stays on screen however
	short the window (the dock sticks to the bottom).
-->
<script lang="ts">
	import { onMount, tick, untrack } from 'svelte';
	import Logo from '../brand/Logo.svelte';
	import Cover from '../ui/Cover.svelte';
	import { L, ui } from '../ui/state.svelte';
	import * as acct from './account-client';
	import type { Question } from './account-client';
	import { listenerCovers, tiles, wall, type CoverTile } from './covers';
	import { took } from './live.svelte';
	import { isAccountName, isRecoveryCode, recoveryGroups, typedName } from './names';
	import { MIN_PASSWORD, passwordHint, passwordLength, passwordProblem } from './password-rules';
	import { copyCode, printCode, saveCodeFile } from './recovery-out';
	import { accountsLikes, likesLead, moveWords, nameSay } from './words';

	type Step = 'start' | 'name' | 'pw' | 'share' | 'code' | 'done' | 'signin' | 'move' | 'opening' | 'newpw' | 'likes' | 'back';
	const FIRST: Record<NonNullable<typeof ui.accountFlow>, Step> = { start: 'start', create: 'name', signin: 'signin', password: 'newpw', likes: 'opening' };

	let dialog = $state<HTMLDialogElement>();
	let step = $state<Step>(untrack(() => FIRST[ui.accountFlow ?? 'start']));
	let busy = $state(false);
	let error = $state<string | null>(null);

	// Create
	let name = $state('');
	let nameTaken = $state<string | null>(null);
	/** A taken name this computer itself asked for a moment ago, with no answer: the account may be the listener's own. */
	let maybeMine = $state<string | null>(null);
	let pw = $state('');
	let peek = $state(false);
	let share = $state<'share' | 'private' | null>(null);
	let code = $state('');
	let skipAsk = $state(false);
	let copied = $state<string | null>(null);

	// Sign in
	let inName = $state('');
	let inPw = $state('');
	let inCode = $state('');
	let useCode = $state(false);
	let newPw = $state('');
	let shown = $state('');
	/** Linked the old way: the listener said yes to ending that link (D17). */
	let moveOk = $state(false);

	// The likes question
	let question = $state.raw<Question | null>(null);
	let merge = $state<'combine' | 'account' | 'device'>('combine');

	/** The listener's covers as they are when a screen first shows them (they don't reshuffle while a step is on screen). */
	let covers = $state.raw<CoverTile[]>(untrack(() => listenerCovers({ likes: L.likes, history: L.history, playlists: L.playlists })));
	const refreshCovers = () => (covers = listenerCovers({ likes: L.likes, history: L.history, playlists: L.playlists }));
	const bigWall = $derived(wall(covers, 6, 8));
	const phoneWall = $derived(wall(covers, 4, 7, 3));
	const four = $derived(tiles(covers, 4));
	const glow = $derived(tiles(covers, 6, 2));

	// ---------------------------------------------------------------- what each field says

	const nameSaid = $derived(nameSay(name, nameTaken, maybeMine));
	const nameBad = $derived(!nameSaid.good);
	const pwSay = $derived(passwordHint(pw, name));
	const pwBad = $derived(passwordProblem(pw, name) !== null);
	const newSay = $derived(passwordHint(newPw, shown));
	const newBad = $derived(passwordProblem(newPw, shown) !== null);
	const bars = (p: string) => Array.from({ length: MIN_PASSWORD }, (_, i) => i < passwordLength(p));
	const formBad = $derived(!isAccountName(inName) || (useCode ? !isRecoveryCode(inCode) : inPw.length === 0));
	const groups = $derived(recoveryGroups(code));
	/** The steps that can't be left half way: a password is being set after a recovery sign-in, or something is being sent. */
	const locked = $derived(busy || step === 'opening' || step === 'newpw');

	const say = (e: unknown) => (e instanceof Error && e.message ? e.message : 'Something went wrong. Try again.');
	const codeOf = (e: unknown) => (e instanceof acct.AccountError ? e.code : undefined);

	// ---------------------------------------------------------------- moving between steps

	/** The sign-up was left: the password typed for it goes, and so does what the core derived from it (its keys, the new
	 *  account's private key), and a recovery code it holds for the screen. */
	function dropSignUp() {
		pw = '';
		acct.discardDraft();
	}

	async function go(to: Step) {
		if (to === 'start' || to === 'signin') dropSignUp();
		step = to;
		error = null;
		skipAsk = false;
		copied = null;
		await tick();
		// Focus follows the step: its field when it has one, else its main button, so Enter and a screen reader land there.
		dialog?.querySelector<HTMLElement>('[data-first]')?.focus();
	}

	function close() {
		if (locked) return;
		// The recovery code is on screen: leaving is skipping it, and that warns first (the step's own buttons do the rest).
		if (step === 'code') return void warnSkip();
		dropSignUp();
		pw = inPw = newPw = code = inCode = '';
		ui.accountFlow = null;
		// The pill and Settings follow what happened here.
		void acct.view().then(took, () => {});
	}

	/** Enter on a picture tile that is already the choice continues, as Enter in a field does. */
	function enterContinues(e: KeyboardEvent, chosen: boolean) {
		if (e.key !== 'Enter' || !chosen) return;
		e.preventDefault();
		(e.currentTarget as HTMLButtonElement).form?.requestSubmit();
	}

	onMount(() => {
		dialog?.showModal();
		void go(step);
		// Opened at the likes question (from Settings, or a toast): ask the mirror again so the counts are today's.
		if (step === 'opening') void afterSignIn();
		if (step === 'newpw') shown = ui.account?.name ?? '';
		// Opened from Your Stash to sign in again (a stale key), or to finish (added by a phone's code): the name is known.
		if (step === 'signin' && !inName) inName = (ui.account?.signedIn ? ui.account.name : ui.account?.spaceAccount) ?? '';
		return () => {
			// However the flow goes away, nothing of a sign-up stays in the core.
			dropSignUp();
			dialog?.close();
		};
	});

	/** The first run after signing in: the question it leaves, if any. Gives up waiting after 20 s (the run carries on in the
	 *  core by itself). */
	async function firstSync(): Promise<Question | null> {
		const ran = await Promise.race([acct.sync().catch(() => null), new Promise<null>((r) => setTimeout(() => r(null), 20_000))]);
		if (ran) return ran.question;
		return (await acct.mirror().catch(() => null))?.question ?? null;
	}

	// ---------------------------------------------------------------- create

	function submitName(e: SubmitEvent) {
		e.preventDefault();
		if (!nameBad) void go('pw');
	}
	function submitPw(e: SubmitEvent) {
		e.preventDefault();
		if (!pwBad) void go('share');
	}
	/** The choice is made: the account is created now (the choice travels with it), then the recovery code is shown. */
	async function submitShare(e: SubmitEvent) {
		e.preventDefault();
		if (!share || busy) return;
		busy = true;
		error = null;
		try {
			took(await acct.create({ name, password: pw, share: share === 'share' }));
			code = await acct.makeRecoveryCode();
			shown = name;
			pw = '';
			busy = false;
			await go('code');
		} catch (x) {
			busy = false;
			if (codeOf(x) === 'taken' || codeOf(x) === 'name') {
				// D19: back to the name, with the password and the choice kept.
				nameTaken = name;
				maybeMine = x instanceof acct.AccountError && x.maybeMine ? name : null;
				await go('name');
			} else if (codeOf(x) === 'password') {
				await go('pw');
				error = say(x);
			} else error = say(x);
		}
	}
	/** "I've saved it": the code is registered now. Skipped, the account has no recovery code. */
	async function saveCode() {
		if (busy) return;
		busy = true;
		error = null;
		try {
			took(await acct.saveRecovery());
			busy = false;
			code = '';
			refreshCovers();
			await go('done');
		} catch (x) {
			busy = false;
			error = say(x);
		}
	}
	/** "Skip for now" (or leaving) asks first: the warning comes into view above the dock, even in a short window. */
	async function warnSkip() {
		skipAsk = true;
		await tick();
		// 'end' with the warning's scroll margin (the dock's height): above the dock. ('nearest' takes it as in view under the dock.)
		document.querySelector('dialog.af .af-caution')?.scrollIntoView({ block: 'end' });
	}
	function skip() {
		if (!skipAsk) return void warnSkip();
		code = '';
		acct.discardDraft(); // the core lets go of the code it held for the screen
		refreshCovers();
		void go('done');
	}

	async function saveFile() {
		const said = await saveCodeFile();
		if (said) copied = said;
	}
	async function copy() {
		copied = (await copyCode(code)) ? 'Copied' : 'Couldn’t copy. Write it down instead.';
	}

	// ---------------------------------------------------------------- sign in

	/** The name came back taken right after this computer tried to make it: sign in with it (the name is filled in). */
	function signInWithIt() {
		inName = name;
		useCode = false;
		void go('signin');
	}

	async function submitSignIn(e?: SubmitEvent) {
		e?.preventDefault();
		if (formBad || busy) return;
		// Linked to a phone the old way: signing in ends that link, so it is asked first (D17).
		if (ui.account?.linkedOldWay && !moveOk) return void (await go('move'));
		busy = true;
		await go('opening');
		try {
			const v = took(await acct.signIn(useCode ? { name: inName, code: inCode } : { name: inName, password: inPw }));
			shown = inName;
			inPw = inCode = '';
			busy = false;
			// Signed in with the recovery code: a new password comes first.
			if (v.mustSetPassword) return void (await go('newpw'));
			await afterSignIn();
		} catch (x) {
			busy = false;
			await go('signin');
			error = say(x);
			dialog?.querySelector<HTMLInputElement>(useCode ? '#af-in-code' : '#af-in-pw')?.select();
		}
	}
	function confirmMove(e: SubmitEvent) {
		e.preventDefault();
		moveOk = true;
		void submitSignIn();
	}
	async function submitNewPw(e: SubmitEvent) {
		e.preventDefault();
		if (newBad || busy) return;
		busy = true;
		error = null;
		try {
			took(await acct.setPassword(newPw));
			newPw = '';
			busy = false;
			await afterSignIn();
		} catch (x) {
			busy = false;
			error = say(x);
		}
	}
	/** Opening: the first merge. It asks about likes only when this computer holds some the account lacks. */
	async function afterSignIn() {
		if (step !== 'opening') await go('opening');
		try {
			if (!shown) shown = ui.account?.name ?? '';
			question = await firstSync();
			refreshCovers();
			merge = 'combine';
		} catch {
			// The sign-in itself is done. Whatever went wrong after it, "Opening" is never where the listener is left.
			question = null;
		}
		await go(question ? 'likes' : 'back');
	}
	async function submitLikes(e: SubmitEvent) {
		e.preventDefault();
		const asked = question;
		if (busy || !asked) return;
		busy = true;
		error = null;
		try {
			const m = await acct.answer(merge === 'combine' ? 'combine' : merge === 'account' ? 'theirs' : 'mine', asked);
			busy = false;
			refreshCovers();
			const again = m.question;
			if (!again) return void (await go('back'));
			if (again.here !== asked.here || again.there !== asked.there || again.both !== asked.both) {
				// The likes changed while the question was open: it is asked again, with today's numbers.
				question = again;
				error = 'Your likes changed since this was counted. Check the numbers again.';
			} else error = m.message ?? 'Couldn’t reach Stash. Try again.';
		} catch {
			busy = false;
			error = 'Couldn’t reach Stash. Try again.';
		}
	}
</script>

{#snippet quad(size: 'lg' | 'md' | 'sm')}
	<span class="af-quad {size}" aria-hidden="true">{#each four as t, i (i)}<Cover artwork={t.artwork} seed={t.seed} min={size === 'sm' ? 64 : 120} class="af-q" eager />{/each}</span>
{/snippet}

{#snippet art(from: number)}
	<span class="af-art" aria-hidden="true">{#each tiles(covers, 3, from) as t, i (i)}<Cover artwork={t.artwork} seed={t.seed} min={200} class="af-a" eager />{/each}</span><span class="af-veil"></span>
{/snippet}

{#snippet tick_()}
	<span class="af-tick" aria-hidden="true"><svg viewBox="0 0 24 24"><path d="M5 12.5l4.5 4.5L19 7"></path></svg></span>
{/snippet}

{#snippet glowBg(low = false)}
	<div class="af-glow" class:low aria-hidden="true">{#each glow as t, i (i)}<Cover artwork={t.artwork} seed={t.seed} min={200} class="af-g" eager />{/each}</div>
	<div class="af-glow-fade" class:low aria-hidden="true"></div>
{/snippet}

{#snippet phoneWallBg(low = false)}
	<div class="af-wall" aria-hidden="true">
		{#each phoneWall as col, c (c)}<div class="af-col">{#each col as t, i (i)}<Cover artwork={t.artwork} seed={t.seed} min={200} class="af-wt" />{/each}</div>{/each}
	</div>
	<div class="af-wall-fade" class:low aria-hidden="true"></div>
{/snippet}

{#snippet back(to: Step, n = 0)}
	<div class="af-bar">
		<button type="button" class="af-ib" aria-label="Back" disabled={busy} onclick={() => go(to)}><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M15 18l-6-6 6-6"></path></svg></button>
		{#if n}<div class="af-steps" role="img" aria-label="Step {n} of 4">{#each [1, 2, 3, 4] as i (i)}<i class:on={i <= n}></i>{/each}</div>{/if}
	</div>
{/snippet}

<dialog
	class="af"
	bind:this={dialog}
	aria-labelledby="af-title"
	oncancel={(e) => {
		e.preventDefault(); // Escape is "Not now", unless a step can't be left half way
		close();
	}}
>
	<div class="af-left" aria-hidden="true">
		<div class="af-bigwall">
			{#each bigWall as col, c (c)}<div class="af-col">{#each col as t, i (i)}<Cover artwork={t.artwork} seed={t.seed} min={200} class="af-bt" />{/each}</div>{/each}
		</div>
		<div class="af-fade"></div>
		<div class="af-pitch">
			<span class="af-wm" inert><Logo /></span>
			<p class="af-pitch-h">Your music.<br />Every device.</p>
			<p class="af-pitch-p">Sign in once. Your likes, playlists and history follow you to your phone, browser and computer.</p>
		</div>
	</div>

	<div class="af-right">
		{#if !locked && step !== 'done' && step !== 'back' && step !== 'code'}
			<button type="button" class="af-x" onclick={close}><span>Not now</span><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18"></path></svg></button>
		{/if}

		<div class="af-sp" data-step={step}>
			{#if step === 'start'}
				{@render phoneWallBg()}
				<div class="af-layer tall start">
					<div class="af-sheet af-grow"></div>
					<div class="af-main af-sheet af-intro">
						<span class="af-wm sm" inert><Logo /></span>
						<h1 class="af-hero" id="af-title">Your music.<br />Every device.</h1>
						<p class="af-lead">Sign in once. Your likes, playlists and history follow you to your phone, browser and computer.</p>
					</div>
					<div class="af-start af-desk">
						{@render quad('lg')}
						<h1 class="af-h1">Get started</h1>
						<p class="af-lead">One name and one password. No email.</p>
					</div>
					<div class="af-dock">
						<button type="button" class="af-cta" data-first onclick={() => go('name')}>Create your Stash</button>
						<button type="button" class="af-cta glass" onclick={() => go('signin')}>I have an account</button>
						<p class="af-note c">Optional. Stash works the same without one.</p>
					</div>
				</div>
			{:else if step === 'name'}
				{@render glowBg()}
				<form class="af-layer" novalidate onsubmit={submitName}>
					{@render back('start', 1)}
					<div class="af-main c">
						{@render quad('lg')}
						<h1 class="af-h1 gap" id="af-title">Pick your Stash name</h1>
						<p class="af-lead">It's how you sign in. Nobody else sees it.</p>
						<div class="af-big">
							<label for="af-name">Stash name</label>
							<div class="af-line">
								<input id="af-name" data-first value={name} oninput={(e) => { name = e.currentTarget.value = typedName(e.currentTarget.value); }} maxlength="24" autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="your_name" aria-describedby="af-name-say" />
							</div>
							<p class="af-say" class:good={nameSaid.good} class:bad={nameSaid.bad} id="af-name-say" role={nameSaid.bad ? 'alert' : undefined}>{nameSaid.text}</p>
						</div>
					</div>
					<div class="af-dock">
						<button type="submit" class="af-cta" disabled={nameBad}>Continue</button>
						{#if maybeMine === name}<button type="button" class="af-link" onclick={signInWithIt}>Sign in with it</button>{/if}
					</div>
				</form>
			{:else if step === 'pw'}
				{@render glowBg()}
				<form class="af-layer" novalidate onsubmit={submitPw}>
					{@render back('name', 2)}
					<div class="af-main c">
						<span class="af-tagline">{@render quad('sm')}{name}</span>
						<h1 class="af-h1 gap2" id="af-title">Make a password</h1>
						<p class="af-lead">A short sentence you'll remember works well.</p>
						<div class="af-big">
							<!-- The name rides along (out of sight) so a password manager saves the pair. -->
							<input class="vh" type="text" autocomplete="username" value={name} readonly tabindex="-1" aria-hidden="true" />
							<label for="af-pw">Password</label>
							<div class="af-line">
								<input id="af-pw" data-first type={peek ? 'text' : 'password'} bind:value={pw} autocomplete="new-password" aria-describedby="af-pw-say" />
								<button type="button" class="af-eye" aria-label={peek ? 'Hide password' : 'Show password'} aria-pressed={peek} onclick={() => (peek = !peek)}>
									<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z"></path><circle cx="12" cy="12" r="3"></circle></svg>
								</button>
							</div>
							<div class="af-meter" class:full={!pwBad} aria-hidden="true">{#each bars(pw) as on, i (i)}<i class:on></i>{/each}</div>
							<p class="af-say" class:good={pwSay.good && !error} class:bad={pwSay.bad || !!error} id="af-pw-say" role={pwSay.bad || error ? 'alert' : undefined}>{error ?? pwSay.text}</p>
						</div>
						<p class="af-note narrow">Stash never sees your password, so it can't reset it. A device you're signed in on can set a new one.</p>
					</div>
					<div class="af-dock"><button type="submit" class="af-cta" disabled={pwBad}>Continue</button></div>
				</form>
			{:else if step === 'share'}
				{@render glowBg()}
				<form class="af-layer" novalidate onsubmit={submitShare}>
					{@render back('pw', 3)}
					<div class="af-main">
						<h1 class="af-h1" id="af-title">Share your listening?</h1>
						<p class="af-lead">Your call. Everything syncs either way.</p>
						<button type="button" class="af-opt first" class:on={share === 'share'} class:off={share === 'private'} aria-pressed={share === 'share'} data-first onclick={() => (share = 'share')} onkeydown={(e) => enterContinues(e, share === 'share')}>
							{@render art(0)}
							{@render tick_()}
							<span class="af-words"><b>Share my listening</b><span>Your plays, skips and likes shape your history and better recommendations.</span></span>
						</button>
						<button type="button" class="af-opt hush" class:on={share === 'private'} class:off={share === 'share'} aria-pressed={share === 'private'} onclick={() => (share = 'private')} onkeydown={(e) => enterContinues(e, share === 'private')}>
							{@render art(0)}
							<span class="af-lock" aria-hidden="true"><svg viewBox="0 0 24 24"><rect x="5" y="11" width="14" height="9" rx="2.5"></rect><path d="M8 11V8a4 4 0 0 1 8 0v3"></path></svg></span>
							{@render tick_()}
							<span class="af-words"><b>Keep it private</b><span>Stash can't read what you play. Your library still syncs.</span></span>
						</button>
						{#if error}<p class="af-say bad" role="alert">{error}</p>{/if}
					</div>
					<div class="af-dock">
						<button type="submit" class="af-cta" disabled={!share || busy}>{#if busy}<span class="af-spin sm" aria-hidden="true"></span>Creating your Stash{:else}Continue{/if}</button>
						<p class="af-note c">Change it any time. You can delete what you shared.</p>
					</div>
				</form>
			{:else if step === 'code'}
				{@render glowBg()}
				<div class="af-layer">
					<div class="af-bar"><span class="af-ib" aria-hidden="true"></span><div class="af-steps" role="img" aria-label="Step 4 of 4"><i class="on"></i><i class="on"></i><i class="on"></i><i class="on"></i></div></div>
					<div class="af-main tight">
						<h1 class="af-h1" id="af-title">Keep this somewhere safe</h1>
						<p class="af-lead">Forget your password with no device signed in, and this code is the only way back.</p>
						<div class="af-key">
							<div class="af-tex" aria-hidden="true">{#each glow as t, i (i)}<Cover artwork={t.artwork} seed={t.seed} min={200} class="af-g" eager />{/each}</div>
							<div class="af-tex2" aria-hidden="true"></div>
							<div class="af-in">
								<div class="af-hd"><span class="af-wm xs" inert><Logo /></span><span class="af-eyebrow">Recovery code</span></div>
								<div class="af-who">{shown}</div>
								<div class="af-grid" role="group" aria-label="Recovery code">{#each groups as g, i (i)}<span>{g}</span>{/each}</div>
							</div>
						</div>
						<div class="af-chips">
							<button type="button" class="af-chip" onclick={saveFile}><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 4v11M7 11l5 5 5-5M5 20h14"></path></svg>Save file</button>
							<button type="button" class="af-chip" onclick={copy}><svg viewBox="0 0 24 24" aria-hidden="true"><rect x="8" y="8" width="12" height="12" rx="2.5"></rect><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"></path></svg>Copy</button>
							<button type="button" class="af-chip" onclick={() => printCode(shown, code)}><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 9V4h10v5M7 17H5a2 2 0 0 1-2-2v-4a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2h-2M7 14h10v6H7z"></path></svg>Print</button>
						</div>
						<p class="af-say" role="status">{copied ?? ''}</p>
						{#if skipAsk}<p class="af-caution" role="alert">Without the code, a forgotten password and no signed-in device means nobody can open your online copy. This computer keeps its own library.</p>{/if}
						{#if error}<p class="af-say bad" role="alert">{error}</p>{/if}
					</div>
					<div class="af-dock">
						<button type="button" class="af-cta" data-first disabled={busy} onclick={saveCode}>{#if busy}<span class="af-spin sm" aria-hidden="true"></span>Saving{:else}I've saved it{/if}</button>
						<button type="button" class="af-link" disabled={busy} onclick={skip}>{skipAsk ? 'Skip anyway' : 'Skip for now'}</button>
					</div>
				</div>
			{:else if step === 'done'}
				{@render glowBg(true)}
				<div class="af-layer tall">
					<div class="af-mid">
						<div class="af-fan" aria-hidden="true">{#each tiles(covers, 3) as t, i (i)}<Cover artwork={t.artwork} seed={t.seed} min={200} class="af-f" eager />{/each}<b><svg viewBox="0 0 24 24"><path d="M5 12.5l4.5 4.5L19 7"></path></svg></b></div>
						<h1 class="af-h1" id="af-title">You're in, {shown}</h1>
						<p class="af-lead">This computer is syncing now. Sign in anywhere else and it's all there.</p>
						<p class="af-note">An account nobody opens for 4 months is deleted. Opening Stash on any device keeps yours.</p>
					</div>
					<div class="af-dock"><button type="button" class="af-cta" data-first onclick={close}>Start listening</button></div>
				</div>
			{:else if step === 'signin'}
				{@render phoneWallBg(true)}
				<form class="af-layer" novalidate onsubmit={submitSignIn}>
					{@render back('start')}
					<div class="af-sheet af-gap"></div>
					<div class="af-main flush">
						<h1 class="af-h1" id="af-title">Welcome back</h1>
						<div class="af-big first">
							<label for="af-in-name">Stash name</label>
							<div class="af-line"><input id="af-in-name" data-first value={inName} oninput={(e) => { inName = e.currentTarget.value = typedName(e.currentTarget.value); }} maxlength="24" autocomplete="username" autocapitalize="none" spellcheck="false" placeholder="your_name" /></div>
						</div>
						{#if useCode}
							<div class="af-big">
								<label for="af-in-code">Recovery code</label>
								<div class="af-line"><input id="af-in-code" class="mono" value={inCode} oninput={(e) => { inCode = e.currentTarget.value = e.currentTarget.value.toUpperCase().slice(0, 29); }} autocomplete="off" autocapitalize="characters" spellcheck="false" placeholder="K7QF-3M2X-…" aria-describedby="af-code-say" /></div>
								<p class="af-say" id="af-code-say">You'll set a new password next.</p>
							</div>
						{:else}
							<div class="af-big">
								<label for="af-in-pw">Password</label>
								<div class="af-line"><input id="af-in-pw" type="password" bind:value={inPw} autocomplete="current-password" /></div>
							</div>
						{/if}
						{#if error}<p class="af-say bad" role="alert">{error}</p>{/if}
						<button type="button" class="af-link left" onclick={() => { useCode = !useCode; error = null; }}>{useCode ? 'Use my password instead' : 'Forgot it? Use my recovery code'}</button>
					</div>
					<div class="af-dock">
						<button type="submit" class="af-cta" disabled={formBad}>Sign in</button>
						<button type="button" class="af-link" onclick={() => go('name')}>Create your Stash instead</button>
					</div>
				</form>
			{:else if step === 'move'}
				{@render glowBg()}
				<form class="af-layer" novalidate onsubmit={confirmMove}>
					{@render back('signin')}
					<div class="af-main c">
						{@render quad('lg')}
						<h1 class="af-h1 gap" id="af-title">This computer is linked</h1>
						<p class="af-lead">{moveWords(ui.account?.phoneName)}</p>
					</div>
					<div class="af-dock">
						<button type="submit" class="af-cta" data-first>Sign in</button>
						<button type="button" class="af-link" onclick={() => go('signin')}>Not now</button>
					</div>
				</form>
			{:else if step === 'opening'}
				{@render glowBg(true)}
				<div class="af-layer tall">
					<div class="af-mid">
						{@render quad('lg')}
						<div class="af-spin" role="status" aria-label="Opening your Stash"></div>
						<h1 class="af-h1 small" id="af-title" tabindex="-1" data-first>Opening your Stash</h1>
						<p class="af-lead">Unlocking it on this computer. Your password never leaves it.</p>
					</div>
				</div>
			{:else if step === 'newpw'}
				{@render glowBg()}
				<form class="af-layer" novalidate onsubmit={submitNewPw}>
					<div class="af-bar"></div>
					<div class="af-main c">
						<span class="af-tagline">{@render quad('sm')}{shown}</span>
						<h1 class="af-h1 gap2" id="af-title">Make a new password</h1>
						<p class="af-lead">You signed in with your recovery code. Set a new password to finish.</p>
						<div class="af-big">
							<input class="vh" type="text" autocomplete="username" value={shown} readonly tabindex="-1" aria-hidden="true" />
							<label for="af-new-pw">New password</label>
							<div class="af-line">
								<input id="af-new-pw" data-first type={peek ? 'text' : 'password'} bind:value={newPw} autocomplete="new-password" aria-describedby="af-new-say" />
								<button type="button" class="af-eye" aria-label={peek ? 'Hide password' : 'Show password'} aria-pressed={peek} onclick={() => (peek = !peek)}>
									<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z"></path><circle cx="12" cy="12" r="3"></circle></svg>
								</button>
							</div>
							<div class="af-meter" class:full={!newBad} aria-hidden="true">{#each bars(newPw) as on, i (i)}<i class:on></i>{/each}</div>
							<p class="af-say" class:good={newSay.good && !error} class:bad={newSay.bad || !!error} id="af-new-say" role={newSay.bad || error ? 'alert' : undefined}>{error ?? newSay.text}</p>
						</div>
						<p class="af-note narrow">Your recovery code still works. Your other devices stay signed in.</p>
					</div>
					<div class="af-dock"><button type="submit" class="af-cta" disabled={newBad || busy}>{#if busy}<span class="af-spin sm" aria-hidden="true"></span>Saving{:else}Save password{/if}</button></div>
				</form>
			{:else if step === 'likes' && question}
				{@render glowBg()}
				<form class="af-layer" novalidate onsubmit={submitLikes}>
					<div class="af-main likes">
						<h1 class="af-h1" id="af-title">This computer has likes too</h1>
						<p class="af-lead">{likesLead(question)}</p>
						<button type="button" class="af-opt s first" class:on={merge === 'combine'} class:off={merge !== 'combine'} aria-pressed={merge === 'combine'} data-first onclick={() => (merge = 'combine')} onkeydown={(e) => enterContinues(e, merge === 'combine')}>
							{@render art(0)}
							{@render tick_()}
							<span class="af-words"><b>Combine them</b><span>Keep every like from both.</span></span>
						</button>
						<button type="button" class="af-opt s two" class:on={merge === 'account'} class:off={merge !== 'account'} aria-pressed={merge === 'account'} onclick={() => (merge = 'account')} onkeydown={(e) => enterContinues(e, merge === 'account')}>
							{@render art(0)}
							{@render tick_()}
							<span class="af-words"><b>Use my account's</b><span>{accountsLikes(question)}</span></span>
						</button>
						<button type="button" class="af-opt s one" class:on={merge === 'device'} class:off={merge !== 'device'} aria-pressed={merge === 'device'} onclick={() => (merge = 'device')} onkeydown={(e) => enterContinues(e, merge === 'device')}>
							{@render art(1)}
							{@render tick_()}
							<span class="af-words"><b>Use this computer's</b><span>Your account's likes become these.</span></span>
						</button>
						{#if error}<p class="af-say bad" role="alert">{error}</p>{/if}
					</div>
					<div class="af-dock">
						<button type="submit" class="af-cta" disabled={busy}>{#if busy}<span class="af-spin sm" aria-hidden="true"></span>Combining{:else}Continue{/if}</button>
						<p class="af-note c">Playlists and history are always combined.</p>
					</div>
				</form>
			{:else}
				{@render glowBg(true)}
				<div class="af-layer tall">
					<div class="af-mid">
						<div class="af-fan" aria-hidden="true">{#each tiles(covers, 3) as t, i (i)}<Cover artwork={t.artwork} seed={t.seed} min={200} class="af-f" eager />{/each}<b><svg viewBox="0 0 24 24"><path d="M5 12.5l4.5 4.5L19 7"></path></svg></b></div>
						<h1 class="af-h1" id="af-title">Welcome back{shown ? `, ${shown}` : ''}</h1>
						<p class="af-lead">Your likes, playlists and history are on this computer now. Songs stream or download as you play them.</p>
					</div>
					<div class="af-dock"><button type="button" class="af-cta" data-first onclick={close}>Start listening</button></div>
				</div>
			{/if}
		</div>
	</div>
</dialog>

<style>
	/* The picked look (mockups of 2026-11-28/29, the web player's build of them): Stash's near-black ground, Space Grotesk over
	   Inter, borderless fields, one white pill, and the listener's own covers. Always dark, whatever the window's theme: it is
	   a room of its own. */
	.af {
		--bg: #06060c; --t1: #f2f2f7; --t2: #b4b4c8; --t3: #8e8ea6;
		--glass: rgb(255 255 255 / .06); --glass2: rgb(255 255 255 / .1);
		--line: rgb(255 255 255 / .12); --line2: rgb(255 255 255 / .22);
		--ok: #4ade80; --err: #fb7185; --wm-ink: #fff;
		position: fixed; inset: 0; width: 100vw; height: 100dvh; max-width: none; max-height: none; margin: 0; padding: 0; border: 0;
		background: var(--bg); color: var(--t1); font: 400 16px/1.5 var(--font-body); -webkit-font-smoothing: antialiased; overflow: hidden;
		color-scheme: dark;
	}
	.af[open] { display: flex; }
	.af::backdrop { background: var(--bg); }
	.af :global(*), .af :global(*::before), .af :global(*::after) { box-sizing: border-box; }
	.af button, .af input { font-family: inherit; color: inherit; }
	.af button:not(:disabled) { cursor: pointer; }
	.af h1, .af p { margin: 0; }
	.af :global(.cv-ph), .af :global(img) { display: block; object-fit: cover; }
	.af button:focus-visible, .af input:focus-visible { outline: 2px solid #fff; outline-offset: 3px; }
	.af input:focus-visible { outline: none; } /* the line under the field lights up instead */

	/* ── left: the wall of the listener's covers, and what an account is for ───────────────────────────────────────── */
	.af-left { position: relative; flex: 1 1 56.5%; max-width: 62%; overflow: hidden; }
	.af-bigwall { position: absolute; left: -70px; top: -150px; width: 900px; height: 1100px; display: flex; gap: 12px; transform: rotate(-7deg); transform-origin: 40% 40%; }
	.af-col { flex: 1 1 0; display: flex; flex-direction: column; gap: 12px; animation: af-drift 46s ease-in-out infinite alternate; }
	.af-col:nth-child(2n) { margin-top: -74px; animation-direction: alternate-reverse; }
	.af-col:nth-child(3n) { margin-top: -34px; animation-duration: 58s; }
	.af-bigwall :global(.af-bt) { flex: none; width: 100%; aspect-ratio: 1; border-radius: 14px; box-shadow: 0 8px 22px rgb(0 0 0 / .5); }
	@keyframes af-drift { from { transform: translateY(0); } to { transform: translateY(-36px); } }
	.af-fade { position: absolute; inset: 0 -2px 0 0; background: linear-gradient(90deg, rgb(6 6 12 / 0) 48%, rgb(6 6 12 / .7) 78%, #06060c 95%), linear-gradient(to bottom, rgb(6 6 12 / .28) 0%, rgb(6 6 12 / 0) 24%, rgb(6 6 12 / .5) 52%, rgb(6 6 12 / .93) 78%, #06060c 100%); }
	.af-pitch { position: absolute; left: 48px; bottom: 44px; width: min(460px, calc(100% - 64px)); display: flex; flex-direction: column; gap: 12px; }
	/* The window's own wordmark. It is a "home" link there; here it is only the mark (`inert`: not a link, not in the tab order). */
	.af-wm { display: block; line-height: 0; }
	.af .af-wm :global(.wm) { height: 36px; }
	.af .af-wm.sm :global(.wm) { height: 32px; }
	.af .af-wm.xs :global(.wm) { height: 18px; }
	.af-pitch-h { font: 700 50px/1.02 var(--font-display); letter-spacing: -1.6px; color: #fff; }
	.af-pitch-p { color: var(--t2); font-size: 17px; line-height: 1.5; max-width: 400px; }

	/* ── right: the steps ──────────────────────────────────────────────────────────────────────────────────────────── */
	.af-right { position: relative; flex: 1 0 556px; min-width: 0; display: flex; align-items: flex-start; justify-content: center; overflow-y: auto; overscroll-behavior: contain; }
	.af-x { position: absolute; right: 18px; top: 16px; z-index: 6; height: 38px; padding: 0 14px 0 16px; border-radius: 19px; border: 1px solid rgb(255 255 255 / .2); background: rgb(255 255 255 / .06); color: #c9c9da; font: 600 13px/1 var(--font-body); display: flex; align-items: center; gap: 8px; }
	.af-x svg { width: 16px; height: 16px; fill: none; stroke: currentColor; stroke-width: 2.2; stroke-linecap: round; }
	.af-sp { position: relative; width: 448px; max-width: 100%; margin-top: 44px; display: flex; flex-direction: column; }
	.af-layer { position: relative; z-index: 1; display: flex; flex-direction: column; }
	/* tall steps fill the window's height (less the margins), never more: their button stays in view */
	.af-layer.tall { min-height: min(600px, calc(100dvh - 88px)); }
	.af .af-sheet, .af-wall, .af-wall-fade, .af-glow, .af-glow-fade { display: none; } /* the narrow layout only */

	.af-hero { font: 700 38px/1.05 var(--font-display); letter-spacing: -1px; }
	/* Balanced, so a heading never leaves one short word alone on its last line ("This computer has likes too"). */
	.af-h1, .af-hero { text-wrap: balance; }
	.af-h1 { font: 700 32px/1.1 var(--font-display); letter-spacing: -.6px; }
	.af-h1.gap { margin-top: 10px; }
	.af-h1.gap2 { margin-top: 18px; }
	.af-h1.small { font-size: 26px; outline: none; }
	.af-lead { color: var(--t2); font-size: 16px; line-height: 1.5; }
	.af-note { color: var(--t3); font-size: 13px; line-height: 1.45; }
	.af-note.c { text-align: center; margin-top: 4px; }
	.af-note.narrow { margin-top: 14px; max-width: 340px; }
	.af-eyebrow { color: var(--t2); font: 600 12px/1 var(--font-body); letter-spacing: 1.6px; text-transform: uppercase; }

	.af-bar { flex: none; display: flex; align-items: center; gap: 12px; height: 60px; padding: 10px 20px 0 12px; }
	.af-ib { flex: none; width: 48px; height: 48px; border: 0; border-radius: 24px; background: transparent; display: grid; place-items: center; }
	.af-ib svg { width: 24px; height: 24px; fill: none; stroke: #fff; stroke-width: 2.2; stroke-linecap: round; stroke-linejoin: round; }
	.af-steps { flex: 1 1 auto; display: flex; gap: 6px; }
	.af-steps i { flex: 1 1 0; height: 3px; border-radius: 2px; background: rgb(255 255 255 / .22); }
	.af-steps i.on { background: #fff; }

	.af-main { flex: none; padding: 16px 24px 14px; display: flex; flex-direction: column; gap: 14px; }
	.af-main.c { align-items: center; text-align: center; padding-top: 18px; }
	.af-main.tight { gap: 12px; }
	.af-main.flush { padding-top: 28px; }
	.af-main.likes { padding-top: 40px; gap: 12px; }
	.af-layer.start { justify-content: center; }
	.af-start { flex: none; display: flex; flex-direction: column; gap: 12px; padding: 0 24px; }
	.af-start :global(.af-quad) { margin-bottom: 14px; }
	.af-start .af-lead { margin-bottom: 2px; }
	/* the main action: stuck to the bottom of the window when the step is taller than it, so it is never scrolled away */
	.af-dock { position: sticky; bottom: 0; z-index: 3; flex: none; padding: 16px 24px 12px; display: flex; flex-direction: column; gap: 10px; background: linear-gradient(to top, var(--bg) 0%, var(--bg) 70%, rgb(6 6 12 / 0) 100%); }
	.af-mid { flex: 1 1 auto; display: flex; flex-direction: column; align-items: center; justify-content: center; text-align: center; gap: 14px; padding: 0 30px; }

	/* the white pill is the one thing to press */
	.af-cta { width: 100%; height: 56px; flex: none; border: 0; border-radius: 28px; background: #fff; color: #0b0b12 !important; font: 700 17px/1 var(--font-display); letter-spacing: -.1px; display: flex; align-items: center; justify-content: center; gap: 10px; transition: transform .12s, opacity .12s, background-color .12s; }
	.af-cta:active:not(:disabled) { transform: scale(.98); }
	.af-cta:disabled { background: rgb(255 255 255 / .14); color: rgb(255 255 255 / .45) !important; }
	.af-cta.glass { background: var(--glass2); color: #fff !important; border: 1px solid var(--line2); backdrop-filter: blur(14px); -webkit-backdrop-filter: blur(14px); }
	.af-link { height: 44px; flex: none; border: 0; background: transparent; color: var(--t2) !important; font: 500 15px/1 var(--font-body); display: flex; align-items: center; justify-content: center; border-radius: 12px; }
	.af-link.left { justify-content: flex-start; align-self: flex-start; }
	.af-chips { display: flex; gap: 8px; }
	.af-chip { flex: 1 1 0; height: 48px; padding: 0 6px; border-radius: 24px; border: 1px solid var(--line2); background: var(--glass); font: 600 14px/1 var(--font-body); display: flex; align-items: center; justify-content: center; gap: 8px; }
	.af-chip svg { width: 18px; height: 18px; fill: none; stroke: currentColor; stroke-width: 2; stroke-linecap: round; stroke-linejoin: round; }

	/* the big field: no box, just your words */
	.af-big { display: flex; flex-direction: column; gap: 10px; margin-top: 14px; }
	.af-big.first { margin-top: 6px; }
	.af-main.c .af-big { width: 100%; align-items: center; }
	.af-big label { color: var(--t2); font: 600 12px/1 var(--font-body); letter-spacing: 1.6px; text-transform: uppercase; }
	.af-line { display: flex; align-items: center; gap: 8px; width: 100%; border-bottom: 2px solid var(--line2); padding-bottom: 10px; transition: border-color .15s; }
	.af-line:focus-within { border-color: #fff; }
	.af-big input:not(.vh) { flex: 1 1 auto; min-width: 0; height: 46px; padding: 0; border: 0; outline: none; background: transparent; font: 600 30px/1 var(--font-display); letter-spacing: -.4px; caret-color: #fff; }
	.af-main.c .af-big input { text-align: center; }
	.af-big input::placeholder { color: rgb(255 255 255 / .28); }
	.af-big input[type='password'] { letter-spacing: 4px; }
	.af-big input.mono { font: 600 19px/1 ui-monospace, 'Cascadia Mono', Consolas, monospace; letter-spacing: 1.5px; }
	.af-eye { flex: none; width: 44px; height: 44px; border: 0; border-radius: 22px; background: transparent; display: grid; place-items: center; }
	.af-eye svg { width: 22px; height: 22px; fill: none; stroke: var(--t2); stroke-width: 2; stroke-linecap: round; stroke-linejoin: round; }
	.af-eye[aria-pressed='true'] svg { stroke: #fff; }
	.af-say { display: flex; align-items: center; gap: 8px; min-height: 22px; font-size: 14px; line-height: 1.4; color: var(--t2); }
	.af-main.c .af-say { justify-content: center; }
	.af-say:empty { position: absolute; width: 1px; height: 1px; min-height: 0; overflow: hidden; clip-path: inset(50%); }
	.af-say.good { color: var(--ok); }
	.af-say.bad { color: var(--err); }
	.af-meter { display: flex; gap: 5px; width: 100%; }
	.af-meter i { flex: 1 1 0; height: 5px; border-radius: 3px; background: rgb(255 255 255 / .16); transition: background .15s; }
	.af-meter i.on { background: #fff; }
	.af-meter.full i.on { background: var(--ok); }
	.af-tagline { display: flex; align-items: center; gap: 10px; color: var(--t1); font: 600 16px/1 var(--font-display); }

	/* the choice: two pictures, not two radio buttons */
	.af-opt { position: relative; flex: none; width: 100%; height: 184px; padding: 0; border: 0; border-radius: 24px; overflow: hidden; text-align: left; background: #12121c; outline: 2px solid transparent; outline-offset: 3px; transition: outline-color .15s, opacity .2s, transform .15s; }
	.af-opt.first { margin-top: 8px; }
	.af-opt.s.first { margin-top: 6px; }
	.af-opt.on { outline-color: #fff; }
	.af-opt.off { opacity: .62; }
	.af-opt:focus-visible { outline-color: rgb(255 255 255 / .7); }
	.af-art { position: absolute; right: -56px; top: 0; bottom: 0; width: 230px; }
	.af-art :global(.af-a) { position: absolute; width: 128px; height: 128px; border-radius: 14px; box-shadow: 0 10px 24px rgb(0 0 0 / .55); }
	.af-art :global(.af-a:nth-child(1)) { right: 104px; top: 40px; transform: rotate(-11deg); }
	.af-art :global(.af-a:nth-child(2)) { right: 50px; top: 22px; transform: rotate(-2deg); }
	.af-art :global(.af-a:nth-child(3)) { right: 0; top: 38px; transform: rotate(9deg); }
	.af-opt.hush .af-art { filter: blur(9px) saturate(.85) brightness(.8); }
	.af-veil { position: absolute; inset: 0; background: linear-gradient(90deg, #12121c 0%, #12121c 36%, rgb(18 18 28 / .55) 54%, rgb(18 18 28 / 0) 80%); }
	.af-lock { position: absolute; right: 62px; top: 60px; width: 64px; height: 64px; border-radius: 50%; background: rgb(255 255 255 / .14); border: 1px solid rgb(255 255 255 / .28); backdrop-filter: blur(8px); -webkit-backdrop-filter: blur(8px); display: grid; place-items: center; }
	.af-lock svg { width: 28px; height: 28px; fill: none; stroke: #fff; stroke-width: 2; stroke-linecap: round; stroke-linejoin: round; }
	.af-words { position: absolute; left: 20px; top: 0; bottom: 0; width: 200px; display: flex; flex-direction: column; justify-content: center; gap: 6px; }
	.af-words b { font: 700 20px/1.15 var(--font-display); letter-spacing: -.3px; white-space: nowrap; color: var(--t1); }
	.af-words span { color: var(--t2); font-size: 14px; line-height: 1.4; }
	.af-tick { position: absolute; right: 14px; top: 12px; width: 28px; height: 28px; border-radius: 50%; background: #fff; display: none; place-items: center; box-shadow: 0 4px 12px rgb(0 0 0 / .5); }
	.af-opt.on .af-tick { display: grid; }
	.af-tick svg { width: 16px; height: 16px; fill: none; stroke: #0b0b12; stroke-width: 3; stroke-linecap: round; stroke-linejoin: round; }
	/* a shorter tile, three in a column: how to bring two sets of likes together */
	.af-opt.s { height: 112px; border-radius: 20px; }
	.af-opt.s .af-art { width: 170px; right: -14px; }
	.af-opt.s .af-art :global(.af-a) { width: 84px; height: 84px; border-radius: 12px; }
	.af-opt.s .af-art :global(.af-a:nth-child(1)) { right: 78px; top: 20px; }
	.af-opt.s .af-art :global(.af-a:nth-child(2)) { right: 40px; top: 10px; }
	.af-opt.s .af-art :global(.af-a:nth-child(3)) { right: 0; top: 20px; }
	.af-opt.s .af-words { width: 230px; gap: 4px; }
	.af-opt.s .af-words b { font-size: 18px; }
	.af-opt.s .af-words span { font-size: 13px; }
	.af-opt.s .af-tick { right: 12px; top: 10px; }
	.af-opt.two .af-art :global(.af-a:nth-child(3)) { display: none; }
	.af-opt.one .af-art :global(.af-a:nth-child(1)), .af-opt.one .af-art :global(.af-a:nth-child(2)) { display: none; }
	.af-opt.one .af-art :global(.af-a:nth-child(3)) { right: 26px; transform: rotate(4deg); }

	/* the recovery code: a card worth keeping */
	.af-key { position: relative; flex: none; margin-top: 4px; border-radius: 26px; overflow: hidden; border: 1px solid var(--line2); background: #101018; box-shadow: 0 24px 50px rgb(0 0 0 / .6); }
	.af-tex { position: absolute; inset: -30px; display: grid; grid-template-columns: repeat(3, 1fr); filter: blur(34px) saturate(1.6); opacity: .5; }
	.af-tex :global(.af-g) { width: 100%; height: 100%; }
	.af-tex2 { position: absolute; inset: 0; background: linear-gradient(160deg, rgb(10 10 18 / .35) 0%, rgb(10 10 18 / .82) 70%); }
	.af-in { position: relative; padding: 20px 20px 18px; display: flex; flex-direction: column; gap: 18px; }
	.af-hd { display: flex; align-items: center; justify-content: space-between; }
	.af-who { font: 700 22px/1.1 var(--font-display); letter-spacing: -.3px; overflow-wrap: anywhere; }
	.af-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 10px 8px; }
	.af-grid span { height: 48px; border-radius: 12px; background: rgb(0 0 0 / .36); border: 1px solid rgb(255 255 255 / .14); display: grid; place-items: center; font: 600 19px/1 ui-monospace, 'Cascadia Mono', Consolas, monospace; letter-spacing: 2px; user-select: all; }
	.af-caution { scroll-margin-bottom: 128px; border-radius: 16px; border: 1px solid rgb(252 211 77 / .38); background: rgb(252 211 77 / .08); padding: 12px 14px; color: #fde68a; font-size: 14px; line-height: 1.45; }

	/* done */
	.af-fan { position: relative; width: 250px; height: 170px; margin-bottom: 14px; }
	.af-fan :global(.af-f) { position: absolute; top: 14px; width: 132px; height: 132px; border-radius: 18px; box-shadow: 0 16px 34px rgb(0 0 0 / .6); }
	.af-fan :global(.af-f:nth-child(1)) { left: 0; transform: rotate(-12deg); }
	.af-fan :global(.af-f:nth-child(2)) { left: 118px; transform: rotate(12deg); }
	.af-fan :global(.af-f:nth-child(3)) { left: 59px; top: 0; z-index: 1; }
	.af-fan b { position: absolute; z-index: 2; left: 50%; bottom: -8px; margin-left: -26px; width: 52px; height: 52px; border-radius: 50%; background: #fff; display: grid; place-items: center; box-shadow: 0 8px 20px rgb(0 0 0 / .5); }
	.af-fan b svg { width: 26px; height: 26px; fill: none; stroke: #0b0b12; stroke-width: 3; stroke-linecap: round; stroke-linejoin: round; }
	.af-spin { width: 46px; height: 46px; margin-top: 8px; border-radius: 50%; border: 3px solid rgb(255 255 255 / .18); border-top-color: #fff; animation: af-spin .9s linear infinite; }
	.af-spin.sm { width: 18px; height: 18px; margin: 0; border-width: 2px; border-color: rgb(11 11 18 / .25); border-top-color: currentColor; }
	@keyframes af-spin { to { transform: rotate(360deg); } }

	/* you: four of your covers in a ring */
	.af-quad { flex: none; width: 76px; height: 76px; border-radius: 50%; overflow: hidden; display: grid; grid-template-columns: 1fr 1fr; grid-template-rows: 1fr 1fr; box-shadow: 0 0 0 2px rgb(255 255 255 / .92), 0 12px 30px rgb(0 0 0 / .6); }
	.af-quad :global(.af-q) { width: 100%; height: 100%; min-width: 0; min-height: 0; }
	.af-quad.lg { width: 112px; height: 112px; box-shadow: 0 0 0 3px rgb(255 255 255 / .92), 0 18px 40px rgb(0 0 0 / .65); }
	.af-quad.sm { width: 44px; height: 44px; box-shadow: 0 0 0 2px rgb(255 255 255 / .9); }

	/* a short window: the steps close up, so as much as can fits above the button */
	@media (min-width: 900px) and (max-height: 700px) {
		.af-sp { margin-top: 16px; }
		.af-opt:not(.s) { height: 150px; }
		.af-opt.s { height: 96px; }
		.af-main.likes { padding-top: 20px; }
		.af-fan { transform: scale(.8); margin: -18px 0 -4px; }
	}
	/* a wide window under 620 px tall (down to Stash's 400): the recovery code's three ways out and the likes' three choices
	   stay above the dock */
	@media (min-width: 900px) and (max-height: 620px) {
		.af-sp { margin-top: 4px; }
		/* the round close button (the words stay for screen readers), clear of the column the step now starts at the top of */
		.af-x { right: 12px; top: 14px; width: 38px; padding: 0; justify-content: center; }
		.af-x span { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
		.af-sp[data-step='code'] .af-lead { display: none; }
		.af-main.tight { gap: 8px; }
		.af-in { padding: 12px 16px; gap: 8px; }
		.af-who { font-size: 18px; }
		.af-grid { gap: 6px; }
		.af-grid span { height: 36px; font-size: 16px; }
		.af-chip { height: 40px; }
		.af-main.likes { padding-top: 8px; gap: 8px; }
		.af-opt:not(.s) { height: 112px; }
		.af-opt.s { height: 74px; }
		.af-opt.s .af-art { transform: scale(.78); transform-origin: 100% 30%; }
		.af-dock { padding-top: 10px; padding-bottom: 10px; gap: 8px; }
		.af-dock .af-cta { height: 50px; }
	}

	/* ── in a narrow window: the phone's own layout (one column, the covers behind the first screens) ─────────────────── */
	@media (max-width: 899.98px) {
		.af-left { display: none; }
		/* flex-start, not stretch: a step taller than the window makes the column taller, and the window scrolls to it
		   (stretched, the column kept the window's height and clipped the rest) */
		.af-right { flex: 1 1 auto; align-items: flex-start; }
		/* a round close button, so the step bar keeps its width (the words stay for screen readers) */
		.af-x { right: 12px; top: 14px; width: 38px; padding: 0; justify-content: center; background: rgb(10 10 18 / .55); backdrop-filter: blur(10px); -webkit-backdrop-filter: blur(10px); color: #fff; }
		.af-x span { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
		/* clip, not hidden: the dock sticks to the window's bottom, which a box that scrolls would take from it */
		.af-sp { width: 100%; max-width: 520px; min-height: 100%; margin: 0 auto; overflow: clip; }
		.af-layer, .af-layer.tall { flex: 1 1 auto; min-height: 0; }
		.af-layer.start { justify-content: flex-start; }
		.af .af-desk { display: none; }
		.af .af-sheet { display: flex; }
		.af-grow { flex: 1 1 auto; min-height: 250px; }
		.af-gap { flex: 0 0 116px; }
		.af-main { flex: 1 1 auto; padding-top: 28px; }
		.af-main.af-intro { flex: none; padding-top: 0; gap: 12px; }
		.af-main.flush { padding-top: 0; }
		.af-main.likes { padding-top: 56px; }
		.af-bar { padding-left: 8px; padding-right: 62px; }
		.af-dock { padding-bottom: 30px; }
		.af-big input.mono { font-size: 16px; letter-spacing: 1px; }
		.af-words { width: 172px; }
		.af-words b { white-space: normal; font-size: 21px; }
		.af-art { right: -22px; }
		.af-opt.s .af-words { width: 196px; }
		.af-opt.s .af-words b { font-size: 18px; }

		.af-wall { display: flex; position: absolute; left: -34px; right: -34px; top: -70px; height: 640px; gap: 10px; transform: rotate(-7deg) scale(1.08); transform-origin: 50% 40%; }
		.af-wall .af-col { gap: 10px; }
		.af-wall .af-col:nth-child(2n) { margin-top: -62px; }
		.af-wall .af-col:nth-child(3n) { margin-top: -28px; }
		.af-wall :global(.af-wt) { flex: none; width: 100%; aspect-ratio: 1; border-radius: 14px; box-shadow: 0 6px 18px rgb(0 0 0 / .45); }
		.af-wall-fade { display: block; position: absolute; inset: 0; background: linear-gradient(to bottom, rgb(6 6 12 / .3) 0%, rgb(6 6 12 / .05) 22%, rgb(6 6 12 / .55) 46%, rgb(6 6 12 / .94) 60%, #06060c 68%); }
		.af-wall-fade.low { background: linear-gradient(to bottom, rgb(6 6 12 / .3) 0%, rgb(6 6 12 / .4) 14%, rgb(6 6 12 / .92) 30%, #06060c 38%); }
		.af-glow { display: grid; grid-template-columns: repeat(3, 1fr); position: absolute; left: -80px; right: -80px; top: -150px; height: 470px; filter: blur(52px) saturate(1.7); opacity: .7; }
		.af-glow.low { top: 60px; opacity: .6; }
		.af-glow :global(.af-g) { width: 100%; height: 100%; }
		.af-glow-fade { display: block; position: absolute; inset: 0; background: linear-gradient(to bottom, rgb(6 6 12 / .1) 0%, rgb(6 6 12 / .55) 26%, rgb(6 6 12 / .92) 44%, #06060c 56%); }
		.af-glow-fade.low { background: radial-gradient(120% 70% at 50% 38%, rgb(6 6 12 / .15) 0%, rgb(6 6 12 / .85) 62%, #06060c 100%); }
	}
	/* A window wider than the 520 px column: the art fades out at its sides instead of stopping at a hard edge. */
	@media (min-width: 521px) and (max-width: 899.98px) {
		.af-wall-fade::after, .af-glow-fade::after { content: ''; position: absolute; inset: 0; background: linear-gradient(90deg, #06060c 0, rgb(6 6 12 / 0) 14%, rgb(6 6 12 / 0) 86%, #06060c 100%); }
	}
	@media (max-width: 899.98px) and (max-height: 720px) {
		.af-grow { min-height: 150px; }
		.af-gap { flex-basis: 48px; }
		.af-opt:not(.s) { height: 150px; }
		.af-opt.s { height: 96px; }
		.af-main.likes { padding-top: 24px; }
	}

	/* a wide window near Stash's 400 px minimum: the narrow layout's compact steps */
	@media (min-width: 900px) and (max-height: 480px) {
		.af-bar { height: 48px; padding-top: 6px; }
		.af-main { padding-top: 6px; gap: 8px; }
		.af-h1 { font-size: 26px; }
		.af-lead { font-size: 15px; line-height: 1.4; }
		.af-opt:not(.s) { height: 88px; border-radius: 20px; }
		.af-opt:not(.s) .af-words b { font-size: 18px; }
		.af-opt:not(.s) .af-words span { font-size: 13px; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
		.af-opt:not(.s) .af-art { transform: scale(.6); transform-origin: 100% 30%; }
		.af-opt.s { height: 64px; }
		.af-opt.s .af-words span { display: -webkit-box; -webkit-line-clamp: 1; line-clamp: 1; -webkit-box-orient: vertical; overflow: hidden; }
		.af-opt.s .af-art { transform: scale(.66); }
	}
	/* The shortest windows (down to Stash's 400 px): every choice of a step still shows above the dock. */
	@media (max-width: 899.98px) and (max-height: 560px) {
		.af-bar { height: 48px; padding-top: 6px; }
		.af-main { padding-top: 8px; gap: 10px; }
		.af-main.likes { padding-top: 14px; }
		.af-h1 { font-size: 26px; }
		.af-lead { font-size: 15px; line-height: 1.45; }
		.af-opt:not(.s) { height: 92px; border-radius: 20px; }
		.af-opt:not(.s) .af-words b { font-size: 18px; }
		.af-opt:not(.s) .af-words span { font-size: 13px; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
		.af-opt:not(.s) .af-art { transform: scale(.62); transform-origin: 100% 30%; }
		.af-main.likes { gap: 8px; }
		.af-opt.s { height: 70px; }
		.af-opt.s .af-art { transform: scale(.74); transform-origin: 100% 30%; }
		.af-opt.s .af-words span { display: -webkit-box; -webkit-line-clamp: 1; line-clamp: 1; -webkit-box-orient: vertical; overflow: hidden; }
		.af-dock { padding: 10px 24px 10px; gap: 8px; }
		.af-dock .af-cta { height: 50px; }
		/* the recovery code: the whole code and its three ways out above the dock */
		.af-sp[data-step='code'] .af-lead { display: none; }
		.af-main.tight { gap: 8px; }
		.af-in { padding: 12px 16px; gap: 8px; }
		.af-who { font-size: 18px; }
		.af-grid { gap: 6px; }
		.af-grid span { height: 34px; font-size: 16px; }
		.af-chip { height: 38px; }
	}
	@media (prefers-reduced-motion: reduce) {
		.af-col, .af-spin { animation: none; }
		.af-cta, .af-opt { transition: none; }
	}
</style>
