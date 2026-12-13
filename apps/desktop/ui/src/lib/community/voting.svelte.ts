/**
 * Voting from a screen: a tap goes to the Community state, and one that needs a Join first opens the inline Join step (InlineJoin.svelte)
 * instead of voting. Desktop keeps its explicit Join (nothing is sent before it); once joined, the tap is made again.
 */
import { communityState } from './live.svelte';
import { community } from './key';
import type { VoteTap } from './community.svelte';

/** The vote waiting on Join, or null when no Join step is open. */
export const joinStep = $state<{ waiting: { id: string; tapped: 1 | -1 } | null }>({ waiting: null });

export function tapVote(id: string, tapped: 1 | -1): VoteTap {
	const r = communityState.vote(id, tapped);
	if (r === 'join') joinStep.waiting = { id, tapped };
	return r;
}

/** Join from the step, then make the vote that was waiting (it may still say the post needs its 30 seconds first). */
export async function joinAndVote(): Promise<void> {
	const w = joinStep.waiting;
	await community.join();
	await communityState.ready();
	joinStep.waiting = null;
	if (w) communityState.vote(w.id, w.tapped);
}
