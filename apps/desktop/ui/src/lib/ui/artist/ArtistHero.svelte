<!-- The artist page's header, as the web player's (ArtistHero): a full-width picture fading into the page, the name set large
     over its bottom-left and the audience line under it. The picture is the artist's banner, else their album covers side by side,
     else their photo blurred, else a calm colour from the name. A fixed height, so nothing below it moves when the picture comes. -->
<script lang="ts">
	import { hueOf } from '../format';
	import type { HeroArt } from './artist-page';

	let { name, line, hero }: { name: string; line: string; hero: HeroArt } = $props();

	const src = $derived(hero.kind === 'banner' || hero.kind === 'photo' ? hero.art[hero.art.length - 1]?.url : undefined);
	let loadedSrc = $state<string>();
	let failedSrc = $state<string>();
	/**
	 * A picture the core answered "busy" (it fetches a few at a time, and a page asks for dozens) is asked again, twice, a moment
	 * later; only then is it given up.
	 */
	let tries = $state(0);
	$effect(() => {
		src;
		tries = 0;
	});
	function missed(at: string | undefined) {
		if (tries >= 2) {
			failedSrc = at;
			return;
		}
		const n = ++tries;
		failedSrc = at;
		setTimeout(() => {
			if (tries === n && failedSrc === at) failedSrc = undefined;
		}, 1500 * n);
	}
	const loaded = $derived(!!src && loadedSrc === src);
	const failed = $derived(!!src && failedSrc === src);
	const len = $derived(Array.from(name).length);
	const hue = $derived(hueOf(name || 'stash'));
</script>

<header class="ah" style="--h:{hue}">
	<div class="ah-art" aria-hidden="true">
		{#if hero.kind === 'banner' && !failed}
			<img class="ah-img" class:in={loaded} crossorigin="anonymous" {src} alt="" fetchpriority="high" decoding="async" draggable="false" onload={() => (loadedSrc = src)} onerror={() => missed(src)} />
		{:else if hero.kind === 'covers'}
			<div class="ah-covers">
				{#each hero.covers as c, i (i)}
					<img crossorigin="anonymous" src={c[c.length - 1]?.url} alt="" decoding="async" draggable="false" />
				{/each}
			</div>
		{:else if hero.kind === 'photo' && !failed}
			<img class="ah-img ah-blur" class:in={loaded} crossorigin="anonymous" {src} alt="" decoding="async" draggable="false" onload={() => (loadedSrc = src)} onerror={() => missed(src)} />
		{/if}
	</div>
	<div class="ah-txt">
		<p class="ah-kind">Artist</p>
		<h1 class="alb-title ah-name" class:long={len > 16} class:xlong={len > 30}>{name}</h1>
		{#if line}<p class="ah-aud">{line}</p>{/if}
	</div>
</header>

<style>
	/* Full width of the main column: the hero takes back the view's gutter (shell.css .views: 24 px, 20 px under 1100 px). */
	.ah {
		--gut: 24px;
		position: relative;
		isolation: isolate;
		height: clamp(280px, 38cqi, 460px);
		margin: calc(-1 * var(--gut)) calc(-1 * var(--gut)) 0;
		overflow: clip;
		background: linear-gradient(160deg, hsl(var(--h) 45% 34%), hsl(calc(var(--h) + 40) 40% 18%));
	}
	@container wp (max-width: 1099.98px) { .ah { --gut: 20px; } }
	.ah-art { position: absolute; inset: 0; z-index: -1; }
	.ah-img { width: 100%; height: 100%; object-fit: cover; object-position: 50% 30%; opacity: 0; transition: opacity 320ms var(--ease-standard); }
	.ah-img.in { opacity: 1; }
	.ah-blur { filter: blur(28px) saturate(1.15); transform: scale(1.2); }
	.ah-covers { display: grid; grid-auto-flow: column; grid-auto-columns: clamp(280px, 38cqi, 460px); height: 100%; }
	.ah-covers img { width: 100%; height: 100%; object-fit: cover; }
	/* The fade into the page: the picture shows at the top, the page's own colour under the name. */
	.ah::after {
		content: '';
		position: absolute;
		inset: 0;
		z-index: -1;
		pointer-events: none;
		background: linear-gradient(
			180deg,
			transparent 0 26%,
			color-mix(in srgb, var(--wp-main) 46%, transparent) 54%,
			color-mix(in srgb, var(--wp-main) 84%, transparent) 78%,
			var(--wp-main) 100%
		);
	}
	.ah-txt { position: absolute; left: var(--gut); right: var(--gut); bottom: 8px; display: grid; gap: 6px; }
	.ah-kind { margin: 0; font: 600 12px/1 var(--font-body); letter-spacing: .08em; text-transform: uppercase; color: var(--wp-text); text-shadow: 0 0 12px var(--wp-main); }
	.ah-name {
		margin: 0;
		font: 700 clamp(40px, 8.5cqi, 96px)/.98 var(--font-display);
		letter-spacing: -.04em;
		color: var(--wp-text);
		text-wrap: balance;
		overflow-wrap: anywhere;
		/* a glow of the page's colour: the name holds on the brightest or busiest picture */
		text-shadow: 0 0 28px color-mix(in srgb, var(--wp-main) 70%, transparent), 0 1px 2px color-mix(in srgb, var(--wp-main) 50%, transparent);
	}
	.ah-name.long { font-size: clamp(34px, 6.4cqi, 72px); }
	.ah-name.xlong { font-size: clamp(28px, 4.8cqi, 56px); }
	.ah-aud { margin: 0; font: 600 14px/1.4 var(--font-body); color: var(--wp-text); text-shadow: 0 0 16px var(--wp-main); }
	@media (prefers-reduced-motion: reduce) { .ah-img { transition: none; } }
	@media (forced-colors: active) { .ah::after { display: none; } .ah-art { display: none; } }
</style>
