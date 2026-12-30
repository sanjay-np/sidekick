/* Prints the layout of the structs that src/voice/sherpa.rs declares, for the numbers in its test.
 *
 *   I=.../sherpa-onnx-v2.0.4-linux-x64-shared/include
 *   gcc -I "$I" tools/voice/layout.c -o work/layout && work/layout
 *
 * Only the header is used: nothing of the library runs. */
#include <stddef.h>
#include <stdio.h>
#include "sherpa-onnx/c-api/c-api.h"

#define SIZE(type) printf("%s %zu\n", #type, sizeof(SherpaOnnx##type))
#define AT(type, field) printf("%s.%s %zu\n", #type, #field, offsetof(SherpaOnnx##type, field))

int main(void) {
  SIZE(OfflineMoonshineModelConfig);
  AT(OfflineMoonshineModelConfig, preprocessor);
  AT(OfflineMoonshineModelConfig, encoder);
  AT(OfflineMoonshineModelConfig, uncached_decoder);
  AT(OfflineMoonshineModelConfig, cached_decoder);
  AT(OfflineMoonshineModelConfig, merged_decoder);

  SIZE(OfflineModelConfig);
  AT(OfflineModelConfig, transducer);
  AT(OfflineModelConfig, tokens);
  AT(OfflineModelConfig, num_threads);
  AT(OfflineModelConfig, debug);
  AT(OfflineModelConfig, provider);
  AT(OfflineModelConfig, model_type);
  AT(OfflineModelConfig, modeling_unit);
  AT(OfflineModelConfig, bpe_vocab);
  AT(OfflineModelConfig, telespeech_ctc);
  AT(OfflineModelConfig, sense_voice);
  AT(OfflineModelConfig, moonshine);
  AT(OfflineModelConfig, fire_red_asr);
  AT(OfflineModelConfig, omnilingual);
  AT(OfflineModelConfig, medasr);

  SIZE(OfflineRecognizerConfig);
  AT(OfflineRecognizerConfig, feat_config);
  AT(OfflineRecognizerConfig, feat_config.sample_rate);
  AT(OfflineRecognizerConfig, feat_config.feature_dim);
  AT(OfflineRecognizerConfig, model_config);
  AT(OfflineRecognizerConfig, lm_config);
  AT(OfflineRecognizerConfig, decoding_method);
  AT(OfflineRecognizerConfig, max_active_paths);
  AT(OfflineRecognizerConfig, hotwords_file);

  SIZE(OfflineRecognizerResult);
  AT(OfflineRecognizerResult, text);

  SIZE(SileroVadModelConfig);
  AT(SileroVadModelConfig, model);
  AT(SileroVadModelConfig, threshold);
  AT(SileroVadModelConfig, min_silence_duration);
  AT(SileroVadModelConfig, min_speech_duration);
  AT(SileroVadModelConfig, window_size);
  AT(SileroVadModelConfig, max_speech_duration);

  SIZE(VadModelConfig);
  AT(VadModelConfig, silero_vad);
  AT(VadModelConfig, sample_rate);
  AT(VadModelConfig, num_threads);
  AT(VadModelConfig, provider);
  AT(VadModelConfig, debug);
  AT(VadModelConfig, ten_vad);

  SIZE(SpeechSegment);
  AT(SpeechSegment, start);
  AT(SpeechSegment, samples);
  AT(SpeechSegment, n);

  SIZE(OfflineTtsSupertonicModelConfig);
  AT(OfflineTtsSupertonicModelConfig, duration_predictor);
  AT(OfflineTtsSupertonicModelConfig, text_encoder);
  AT(OfflineTtsSupertonicModelConfig, vector_estimator);
  AT(OfflineTtsSupertonicModelConfig, vocoder);
  AT(OfflineTtsSupertonicModelConfig, tts_json);
  AT(OfflineTtsSupertonicModelConfig, unicode_indexer);
  AT(OfflineTtsSupertonicModelConfig, voice_style);

  SIZE(OfflineTtsModelConfig);
  AT(OfflineTtsModelConfig, vits);
  AT(OfflineTtsModelConfig, num_threads);
  AT(OfflineTtsModelConfig, debug);
  AT(OfflineTtsModelConfig, provider);
  AT(OfflineTtsModelConfig, matcha);
  AT(OfflineTtsModelConfig, supertonic);

  SIZE(OfflineTtsConfig);
  AT(OfflineTtsConfig, model);
  AT(OfflineTtsConfig, rule_fsts);
  AT(OfflineTtsConfig, max_num_sentences);
  AT(OfflineTtsConfig, rule_fars);
  AT(OfflineTtsConfig, silence_scale);

  SIZE(GeneratedAudio);
  AT(GeneratedAudio, samples);
  AT(GeneratedAudio, n);
  AT(GeneratedAudio, sample_rate);

  SIZE(GenerationConfig);
  AT(GenerationConfig, silence_scale);
  AT(GenerationConfig, speed);
  AT(GenerationConfig, sid);
  AT(GenerationConfig, reference_audio);
  AT(GenerationConfig, reference_audio_len);
  AT(GenerationConfig, reference_sample_rate);
  AT(GenerationConfig, reference_text);
  AT(GenerationConfig, num_steps);
  AT(GenerationConfig, extra);
  AT(GenerationConfig, phoneme_codepoints);
  AT(GenerationConfig, phoneme_codepoints_lens);
  AT(GenerationConfig, phoneme_codepoints_num_sentences);
  AT(GenerationConfig, tokens);
  AT(GenerationConfig, tokens_lens);
  AT(GenerationConfig, tokens_num_sentences);
  return 0;
}
