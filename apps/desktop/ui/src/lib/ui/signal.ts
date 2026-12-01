/**
 * Format and signal path: what the song playing is, and what happens to it on the way to the sound card, in the words and colours
 * of the Stash Android app. Everything here is read from what the core's audio engine reports (`signal`), not from a file's label.
 */
import type { Signal, Tier } from '../api';

const CODECS: Record<string, string> = { flac: 'FLAC', alac: 'ALAC', mp3: 'MP3', aac: 'AAC', opus: 'Opus', vorbis: 'Vorbis', wavpack: 'WavPack', ape: 'APE' };
const LOSSLESS = ['flac', 'alac', 'wavpack', 'ape'];
const LOSSY = ['mp3', 'mp2', 'aac', 'opus', 'vorbis', 'wma', 'ac3', 'eac3'];

const isPcm = (codec: string) => codec.startsWith('pcm');
export const isLossless = (codec: string | null | undefined): boolean => !!codec && (isPcm(codec) || LOSSLESS.includes(codec));
export const isLossy = (codec: string | null | undefined): boolean => !!codec && LOSSY.includes(codec);

/** "flac" → "FLAC", "pcm_s16le" → "PCM"; an unknown codec in capitals. */
export function codecName(codec: string | null | undefined): string {
	if (!codec) return '';
	if (isPcm(codec)) return 'PCM';
	return CODECS[codec] ?? codec.toUpperCase();
}

/** "44.1 kHz", "96 kHz". */
export const kHz = (rate: number | null | undefined): string => (rate ? `${Number((rate / 1000).toFixed(1))} kHz` : '');

/**
 * The bit depth, from the format the engine decodes to: s16 is 16-bit; s32 carries a 24-bit file as well as a 32-bit one, so it is
 * 24-bit when the file is known to be (the library says so: `sourceBitDepth`, or the codec's own name does: `pcm_s24le`) and 32-bit
 * otherwise; float is 32-bit float.
 */
export function bitDepth(format: string | null | undefined, sourceBitDepth?: number | null, codec?: string | null): string {
	const plain = (format ?? '').replace(/p$/, '');
	if (plain === 's32') return sourceBitDepth === 24 || /^pcm_[su]24/.test(codec ?? '') ? '24-bit' : '32-bit';
	if (plain === 'float' || plain === 'flt') return '32-bit float';
	if (plain === 'double' || plain === 'dbl') return '64-bit float';
	const bits = /^[su](\d+)$/.exec(plain);
	return bits ? `${bits[1]}-bit` : '';
}

/**
 * The format badge: "FLAC · 24-bit/44.1 kHz". A lossy codec has no bit depth of its own (the engine decodes it to whatever it
 * likes), so it shows the sample rate alone: "MP3 · 44.1 kHz". Null when the codec is not known (no badge).
 */
export function formatLabel(signal: Signal | null | undefined, sourceBitDepth?: number | null): string | null {
	const codec = codecName(signal?.codec);
	if (!signal || !codec) return null;
	const rate = kHz(signal.decoded.sample_rate);
	const bits = isLossy(signal.codec) ? '' : bitDepth(signal.decoded.format, sourceBitDepth, signal.codec);
	const detail = bits && rate ? `${bits}/${rate}` : bits || rate;
	return detail ? `${codec} · ${detail}` : codec;
}

export type Verdict = { word: 'Bit-perfect' | 'Lossless' | 'Lossless + your EQ' | 'Resampled' | 'Lossy'; color: string };

export const VERDICTS = {
	bitPerfect: { word: 'Bit-perfect', color: '#6EE7B7' },
	lossless: { word: 'Lossless', color: '#93C5FD' },
	equalized: { word: 'Lossless + your EQ', color: '#C4B5FD' },
	resampled: { word: 'Resampled', color: '#FCD34D' },
	lossy: { word: 'Lossy', color: '#9CA3AF' }
} as const satisfies Record<string, Verdict>;

/**
 * The verdict beside the badge. A lossy codec is Lossy whatever happens after it. Otherwise: Resampled when the engine changes the
 * sample rate; Lossless + your EQ for a lossless codec that Stash's equalizer changes on the way; Bit-perfect when Stash has the
 * sound card alone and the samples go out untouched (same format, volume at 100, no ReplayGain, the equalizer off, speed 1); Lossless for a
 * lossless codec that is not bit-perfect (the system's mixer is in the way, the sample format was changed, or the samples were made
 * louder or softer, or the speed is not 1: the engine changes the samples to play faster or slower). The equalizer always rules out Bit-perfect: it changes the samples. Null when the codec is not known.
 */
export function verdict(signal: Signal | null | undefined, speed = 1): Verdict | null {
	if (!signal) return null;
	if (isLossy(signal.codec)) return VERDICTS.lossy;
	if (signal.resampled) return VERDICTS.resampled;
	if (signal.equalized && isLossless(signal.codec)) return VERDICTS.equalized;
	if (signal.mode === 'exclusive' && !signal.converted && !signal.scaled && !signal.equalized && speed === 1) return VERDICTS.bitPerfect;
	if (isLossless(signal.codec)) return VERDICTS.lossless;
	return null;
}

const TIERS: Record<Tier, string> = { low: 'low', high: 'high', lossless: 'lossless', hires: 'hi-res' };

/**
 * Where an add-on's stream comes from and what the add-on said it is ("Demo folder · lossless"), and whether the sound agrees: an
 * add-on that said lossless or hi-res while the engine decodes a lossy codec, or said hi-res while the samples are CD's, is told so.
 */
export function origin(addonName: string | null, tier: Tier | null, signal: Signal | null | undefined, sourceBitDepth?: number | null): { text: string; disagrees: boolean } | null {
	if (!addonName) return null;
	if (!tier) return { text: addonName, disagrees: false };
	const said = TIERS[tier] ?? tier;
	const codec = signal?.codec ?? '';
	if ((tier === 'lossless' || tier === 'hires') && isLossy(codec)) return { text: `${addonName} said ${said}; this is ${codecName(codec)}`, disagrees: true };
	const rate = signal?.decoded.sample_rate ?? null;
	const format = (signal?.decoded.format ?? '').replace(/p$/, '');
	if (tier === 'hires' && rate !== null && rate <= 48_000 && format === 's16') return { text: `${addonName} said ${said}; this is ${[bitDepth(format, sourceBitDepth), kHz(rate)].filter(Boolean).join(' ')}`, disagrees: true };
	return { text: `${addonName} · ${said}`, disagrees: false };
}

/** One line of the signal-path panel; `color` is set when the line should stand out (the verdict's, or a source that disagrees). */
export type PathRow = { label: string; value: string; color?: string };

/** What the panel needs besides the engine's `signal`. */
export type PathInput = {
	signal: Signal | null | undefined;
	sourceBitDepth?: number | null;
	/** The add-on's name and what it said the stream is, for an add-on's stream. */
	addonName?: string | null;
	tier?: Tier | null;
	/** The equalizer's description, when it changes the sound. */
	eq?: string | null;
	speed?: number;
	tuning?: number;
};

/**
 * The signal path as short labelled rows (Format, Source, Sound, Output, Equalizer, Speed, Tuning): only those the app has
 * something to say for. "Sound" is the verdict, with the output rate when the engine resamples.
 */
export function pathRows(i: PathInput): PathRow[] {
	const sig = i.signal;
	const rows: PathRow[] = [];
	const fmt = formatLabel(sig, i.sourceBitDepth);
	if (fmt) rows.push({ label: 'Format', value: fmt.replace(' · ', ', ').replace('/', ', ') });
	const from = origin(i.addonName ?? null, i.tier ?? null, sig, i.sourceBitDepth);
	if (from) rows.push({ label: 'Source', value: from.text, color: from.disagrees ? VERDICTS.resampled.color : undefined });
	const says = verdict(sig, i.speed);
	if (says) {
		const to = says === VERDICTS.resampled && sig?.output.sample_rate ? ` to ${kHz(sig.output.sample_rate)}` : '';
		rows.push({ label: 'Sound', value: `${says.word}${to}`, color: says.color });
	}
	const how = sig?.mode === 'exclusive' ? 'exclusive' : sig?.mode === 'shared' ? 'shared' : '';
	// a short driver id (wasapi, alsa) is an acronym
	const driver = sig?.driver && /^[a-z0-9]{1,6}$/i.test(sig.driver) ? sig.driver.toUpperCase() : sig?.driver;
	const out = [driver, how].filter(Boolean).join(' · ');
	if (out) rows.push({ label: 'Output', value: out });
	if (sig?.equalized && i.eq) rows.push({ label: 'Equalizer', value: i.eq });
	if (i.speed && i.speed !== 1) rows.push({ label: 'Speed', value: `${Number.isInteger(i.speed) ? i.speed : Number(i.speed.toFixed(2))}x` });
	if (i.tuning && i.tuning !== 440) rows.push({ label: 'Tuning', value: `A = ${i.tuning} Hz` });
	return rows;
}

/** What the sound card gets right now, in a few words (Settings › Sound › Advanced): the rate in and out, and whether
 * it is changed on the way. Null when nothing is open. */
export function outputSentence(signal: Signal | null | undefined): string | null {
	if (!signal || !signal.output.sample_rate) return null;
	const out = kHz(signal.output.sample_rate);
	const rate = signal.resampled && signal.decoded.sample_rate ? `${kHz(signal.decoded.sample_rate)} in, ${out} out` : out;
	const what = signal.resampled ? 'resampled' : signal.converted || signal.scaled ? 'changed by volume or format' : signal.equalized ? 'your equalizer' : 'unchanged';
	return `Now: ${rate} · ${what}`;
}
