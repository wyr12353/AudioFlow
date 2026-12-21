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

void *audioflow_dsp_create(
    double sample_rate_hz,
    uint32_t channels,
    double global_gain_db,
    const AudioFlowDspBand *left_bands,
    uint32_t left_count,
    const AudioFlowDspBand *right_bands,
    uint32_t right_count);
void audioflow_dsp_destroy(void *processor);
uint32_t audioflow_dsp_reset(void *processor);
uint32_t audioflow_dsp_process(
    void *processor,
    const float *input,
    float *output,
    uint32_t frame_count);

#ifdef __cplusplus
}
#endif
