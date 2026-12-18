#pragma once
#include <stdint.h>
#include <stddef.h>
#ifdef __cplusplus
extern "C" {
#endif
// One instance per process. Start before using; stop all callbacks before shutdown.
void pico_init(void);
void pico_shutdown(void);
// UTF-8 NUL-terminated JSON. 1 if enqueued, 0 if rejected. See protocol.md.
int32_t pico_command(const char *json);
// Write UTF-8 including NUL. Returns bytes excluding NUL or 0 if too small/unavailable.
size_t pico_snapshot(char *out, size_t capacity); // 64KiB recommended
size_t pico_take_refresh(char *out, size_t capacity); // one-shot, 4096 bytes JSON {endpoint,refresh}. Store in OS vault.
// Audio backend only. Mono float 48kHz, samples <= 8192 per call.
void pico_input(const float *pcm, size_t samples);
void pico_output(float *pcm, size_t samples);
void pico_game_audio(const float *pcm, size_t samples);
// One Annex B access unit incl SPS/PPS at keyframes. Max 4 MiB.
// tick is 90kHz, wraps naturally. Return 1 to request keyframe, 0 otherwise.
int32_t pico_video_in(const uint8_t *data, size_t size, uint32_t tick);
size_t pico_video_out(uint8_t *out, size_t capacity, uint32_t *tick);
#ifdef __cplusplus
}
#endif
