<!-- The artist page's About card, as the web player's (Spotify's anatomy): a large photo with the audience line set on it, a few
     lines of the bio with More / Less, and the bio's credit, always shown under whatever of the text is shown (a Wikipedia text is
     CC BY-SA). The box holds the name's colour and letters until a photo comes, so nothing moves when it does. -->
<script lang="ts">
	import type { Artwork } from '../../api';
	import type { ArtistBio } from '../../sources/contract';
	import { hueOf } from '../format';
	import { creditIsSentence, initials, paragraphs } from './artist-page';

	let { name, photo, bio, line }: { name: string; photo?: Artwork[]; bio?: ArtistBio; line: string } = $props();

	/** A collapsed bio shows its first paragraph's opening lines; More shows it all. */
	const MORE_AT = 280;
	let open = $state(false);
	const paras = $derived(bio ? paragraphs(bio.text) : []);
	const long = $derived(paras.length > 1 || (paras[0]?.length ?? 0) > MORE_AT);
	const shown = $derived(open ? paras : paras.slice(0, 1));
	const pic = $derived(photo?.[photo.length - 1]?.url);
	let failed = $state<string>();
	/** A picture answered "busy" is asked again, twice, a moment later (as the hero's), before the letters stay. */
	let tries = 0;
	function missed(at: string) {
		failed = at;
		if (tries >= 2) return;
		const n = ++tries;
		setTimeout(() => {
			if (failed === at) failed = undefined;
		}, 1500 * n);
	}
	const id = `ab${Math.random().toString(36).slice(2, 8)}`;
</script>

<section class="ab" aria-labelledby="{id}-h">
	<h2 class="vh2" id="{id}-h">About</h2>
	<div class="ab-card" class:solo={!bio}>
		<div class="ab-pic" style="--h:{hueOf(name)}">
			{#if pic && failed !== pic}
				<img crossorigin="anonymous" src={pic} alt="Photo of {name}" loading="lazy" decoding="async" draggable="false" onerror={() => pic && missed(pic)} />
			{:else}
				<span class="ab-ph" aria-hidden="true">{initials(name)}</span>
			{/if}
			{#if line}<p class="ab-aud">{line}</p>{/if}
		</div>
		<div class="ab-txt">
			{#if bio}
				<div class="ab-bio" class:clamp={!open && long} id="{id}-bio">
					{#each shown as p, i (i)}<p>{p}</p>{/each}
				</div>
				{#if long}
					<button type="button" class="more-btn ab-more" aria-expanded={open} aria-controls="{id}-bio" onclick={() => (open = !open)}>{open ? 'Less' : 'More'}</button>
				{/if}
				{#if bio.credit}
					<p class="ab-credit">{creditIsSentence(bio.credit) ? '' : 'From '}{bio.credit}</p>
				{/if}
			{/if}
		</div>
	</div>
</section>

<style>
	.ab { margin-top: 32px; }
	.ab-card { display: grid; grid-template-columns: minmax(220px, 360px) minmax(0, 1fr); overflow: clip; border-radius: 16px; background: var(--wp-hover); max-width: 980px; }
	@container main (max-width: 599.98px) { .ab-card { grid-template-columns: minmax(0, 1fr); } }
	/* a photo and its line, no text: the photo alone */
	.ab-card.solo { grid-template-columns: minmax(0, 1fr); max-width: 360px; }
	.solo .ab-txt { display: none; }
	.ab-pic { position: relative; align-self: start; aspect-ratio: 1; background: linear-gradient(160deg, hsl(var(--h) 45% 34%), hsl(calc(var(--h) + 40) 40% 18%)); }
	.ab-pic img { display: block; width: 100%; height: 100%; object-fit: cover; object-position: 50% 25%; }
	.ab-ph { display: grid; place-items: center; height: 100%; padding-bottom: 12%; font: 600 clamp(48px, 9cqi, 96px)/1 var(--font-display); letter-spacing: -.02em; color: rgb(255 255 255 / .82); }
	/* the audience line on the photo: always on a dark scrim, so white reads in both themes */
	.ab-pic::after { content: ''; position: absolute; inset: 45% 0 0; background: linear-gradient(180deg, transparent, rgb(0 0 0 / .62)); pointer-events: none; }
	.ab-aud { position: absolute; z-index: 1; left: 16px; right: 16px; bottom: 14px; margin: 0; font: 700 16px/1.3 var(--font-body); color: #fff; text-shadow: 0 1px 3px rgb(0 0 0 / .5); }
	.ab-txt { display: grid; align-content: start; justify-items: start; gap: 4px; min-width: 0; padding: 20px 24px 22px; }
	.ab-bio { max-width: 68ch; font: 400 15px/1.6 var(--font-body); color: var(--wp-text); }
	.ab-bio p { margin: 0 0 10px; }
	.ab-bio p:last-child { margin-bottom: 0; }
	.ab-bio.clamp p { display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 5; line-clamp: 5; overflow: hidden; }
	.ab-more { margin-top: 10px; }
	.ab-credit { margin: 14px 0 0; font: 400 12px/1.5 var(--font-body); color: var(--wp-text-2); }
</style>
