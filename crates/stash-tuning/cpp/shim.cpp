// A small C face for Android's engine core (stash_tuning_core.h, vendored verbatim): create, destroy, latency, set the
// factor, reset, and process a chunk of interleaved floats in place. No settings live here; the engine's are
// Android's. The Rust side (src/stage.rs) wraps these.

#include <cstring>

#include "stash_tuning_core.h"

namespace {
inline stash_tuning::Tuner *from(void *handle) { return static_cast<stash_tuning::Tuner *>(handle); }
}  // namespace

extern "C" {

// A stage for channels x rate, or null (bad format, out of memory).
void *stash_tuning_shim_create(int channels, int rate) { return stash_tuning::create(channels, rate); }

void stash_tuning_shim_destroy(void *t) {
    if (t != nullptr) stash_tuning::destroy(from(t));
}

int stash_tuning_shim_latency(void *t) { return t == nullptr ? 0 : stash_tuning::latency(from(t)); }

void stash_tuning_shim_set_factor(void *t, float factor) {
    if (t != nullptr) stash_tuning::setFactor(from(t), factor);
}

void stash_tuning_shim_reset(void *t) {
    if (t == nullptr) return;
    try { stash_tuning::reset(from(t)); } catch (...) {}
}

// Retunes `frames` interleaved frames of `samples` in place. Returns 0 (ok), 1 (the output went non-finite: the stage
// restarted and the chunk is silence), 2 (the library threw: restarted, chunk silence), 3 (out of memory: the chunk is
// left as it was) or 4 (bad arguments: left as it was).
int stash_tuning_shim_process(void *handle, float *samples, int frames) {
    auto *t = from(handle);
    if (t == nullptr || samples == nullptr || frames <= 0) return 4;
    const size_t n = static_cast<size_t>(frames) * static_cast<size_t>(t->channels);
    if (!stash_tuning::reserve(t, frames)) return 3;
    std::memcpy(t->in.data(), samples, n * sizeof(float));
    const auto result = stash_tuning::process(t, frames);
    std::memcpy(samples, t->out.data(), n * sizeof(float));
    switch (result) {
        case stash_tuning::Result::kOk: return 0;
        case stash_tuning::Result::kResetNonFinite: return 1;
        default: return 2;
    }
}

}  // extern "C"
