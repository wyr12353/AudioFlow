#pragma once

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct AudioFlowDspBand {
    uint32_t filter_type;
    uint32_t enabled;
    double frequency_hz;
    double gain_db;
    double q;
} AudioFlowDspBand;

typedef struct AudioFlowDspOptions {
    uint32_t limiter_enabled;
    uint32_t crossfeed_mode;
    uint32_t channel_mode;
    uint32_t loudness_enabled;
    double balance_db;
    double loudness_strength;
    double loudness_ref_volume;
    double current_volume;
} AudioFlowDspOptions;

void *audioflow_dsp_create(
    double sample_rate_hz,
    uint32_t channels,
    double global_gain_db,
    const AudioFlowDspBand *left_bands,
    uint32_t left_count,
    const AudioFlowDspBand *right_bands,
    uint32_t right_count);
void *audioflow_dsp_create_v2(
    double sample_rate_hz,
    uint32_t channels,
    double global_gain_db,
    const AudioFlowDspBand *left_bands,
    uint32_t left_count,
    const AudioFlowDspBand *right_bands,
    uint32_t right_count,
    const AudioFlowDspOptions *options);
void audioflow_dsp_destroy(void *processor);
uint32_t audioflow_dsp_reset(void *processor);
uint32_t audioflow_dsp_process(
    void *processor,
    const float *input,
    float *output,
    uint32_t frame_count);
uint32_t audioflow_dsp_attach_convolver_wav(
    void *processor,
    const uint8_t *wav_bytes,
    size_t wav_len,
    double mix,
    double gain_db);
uint32_t audioflow_dsp_take_peak_gr_mdb(void *processor);

#ifdef __cplusplus
}
#endif
