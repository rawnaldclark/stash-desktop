/* Stash's Tuning engine: the C ABI of stash_tuning.dll (libstash_tuning.so / .dylib elsewhere), version 1.
 *
 * What a player (a patched libmpv) loads to retune music the way the Stash phone app does: Signalsmith Stretch with
 * Android's settings, its 60 cents-per-second glide and its soft limiter.
 *
 * Contract
 * - Check stash_tuning_version() first; refuse a major version you do not know (this header is version 1).
 * - One stage per output stream. All of its calls come from one thread at a time. Every function accepts a NULL
 *   handle and then does nothing (or returns 0).
 * - Audio is interleaved 32-bit float, in place, any chunk size: the output does not depend on it.
 * - A stage delays its audio by stash_tuning_latency() frames (a few hundred ms: stash_tuning_latency says exactly).
 *   Every chunk in gives the same number of frames out. The end of a stream is yours: feed latency frames of silence
 *   through stash_tuning_process() to get the tail out.
 * - The stage belongs in the path only while stash_tuning_active() is 1 (a reference other than 440 Hz), decided at a
 *   stream boundary (an open, or after a seek): when it is 0, leave the samples alone and add no delay.
 */
#ifndef STASH_TUNING_H
#define STASH_TUNING_H

#ifdef __cplusplus
extern "C" {
#endif

#if defined(_WIN32)
#define STASH_TUNING_API __declspec(dllimport)
#else
#define STASH_TUNING_API
#endif

/* 1. */
STASH_TUNING_API int stash_tuning_version(void);

/* A stage for `channels` x `rate` Hz at standard (no retuning), or NULL (format refused, out of memory). */
STASH_TUNING_API void *stash_tuning_create(int channels, int rate);
STASH_TUNING_API void stash_tuning_destroy(void *t);

/* The delay from input to output, in frames; fixed for the stage's life. */
STASH_TUNING_API int stash_tuning_latency(void *t);

/* The reference A in Hz (392 to 494, to a tenth; anything else is clamped, not a number is 440) and the song's own
 * offset from the 440 grid in cents (within +-50; 0 for a standard recording or none known). A new reference applies on
 * the next process call, together with the offset; a new offset on its own glides at 60 cents a second. */
STASH_TUNING_API void stash_tuning_set(void *t, double hz, double song_cents);

/* 1 while what is set retunes the music (a reference other than 440 Hz), else 0. */
STASH_TUNING_API int stash_tuning_active(void *t);

/* A seek or flush: the stage and its limiter are emptied and what was set applies at once. */
STASH_TUNING_API void stash_tuning_reset(void *t);

/* Retunes `frames` interleaved float frames in place: the stage, then the limiter. */
STASH_TUNING_API void stash_tuning_process(void *t, float *interleaved, int frames);

#ifdef __cplusplus
}
#endif

#endif /* STASH_TUNING_H */
