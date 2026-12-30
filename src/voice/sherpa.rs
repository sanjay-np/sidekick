//! sherpa-onnx, the library that listens and speaks, opened at run time.
//!
//! Only its C interface is used, and only of the one version whose structs are written down here:
//! with another version they could mean something else. Nothing of it is needed to build her.

use std::ffi::{CStr, CString, c_char, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{NonNull, null};

use anyhow::{Context, Result, bail, ensure};

/// The only version that will do.
pub const VERSION: &str = "2.0.4";
/// What the listening models want, in samples a second.
pub const HEARING_RATE: i32 = 16_000;
/// How many rounds the speaking model takes to clean up a sentence: more sounds better, and takes longer.
const STEPS: i32 = 8;

type Text = *const c_char;
/// Settings of models that aren't used. They stay zero, but take their room.
type Unused<const WORDS: usize> = [u64; WORDS];

#[repr(C)]
struct MoonshineConfig {
    preprocessor: Text,
    encoder: Text,
    uncached_decoder: Text,
    cached_decoder: Text,
    merged_decoder: Text,
}

#[repr(C)]
struct ListenerModel {
    transducer_to_tdnn: Unused<12>,
    tokens: Text,
    num_threads: i32,
    debug: i32,
    provider: Text,
    model_type: Text,
    modeling_unit: Text,
    bpe_vocab: Text,
    telespeech_ctc: Text,
    sense_voice: Unused<3>,
    moonshine: MoonshineConfig,
    fire_red_asr_to_wenet_ctc: Unused<10>,
    omnilingual: Text,
    medasr_to_kaldi: Unused<27>,
}

#[repr(C)]
struct ListenerConfig {
    sample_rate: i32,
    feature_dim: i32,
    model: ListenerModel,
    lm: Unused<2>,
    decoding_method: Text,
    max_active_paths: i32,
    hotwords_to_ctc_fst: Unused<10>,
}

/// Only its beginning: it is never made here, just read.
#[repr(C)]
struct Heard {
    text: Text,
}

#[repr(C)]
struct SileroConfig {
    model: Text,
    threshold: f32,
    min_silence_duration: f32,
    min_speech_duration: f32,
    window_size: i32,
    max_speech_duration: f32,
}

#[repr(C)]
struct PausesConfig {
    silero: SileroConfig,
    sample_rate: i32,
    num_threads: i32,
    provider: Text,
    debug: i32,
    ten: Unused<4>,
}

#[repr(C)]
struct Segment {
    start: i64,
    samples: *mut f32,
    n: i32,
}

#[repr(C)]
struct SupertonicConfig {
    duration_predictor: Text,
    text_encoder: Text,
    vector_estimator: Text,
    vocoder: Text,
    tts_json: Text,
    unicode_indexer: Text,
    voice_style: Text,
}

#[repr(C)]
struct SpeakerModel {
    vits: Unused<7>,
    num_threads: i32,
    debug: i32,
    provider: Text,
    matcha_to_pocket: Unused<37>,
    supertonic: SupertonicConfig,
}

#[repr(C)]
struct SpeakerConfig {
    model: SpeakerModel,
    rule_fsts: Text,
    max_num_sentences: i32,
    rule_fars: Text,
    silence_scale: f32,
}

#[repr(C)]
struct Audio {
    samples: *const f32,
    n: i32,
    sample_rate: i32,
}

#[repr(C)]
struct Manner {
    silence_scale: f32,
    speed: f32,
    sid: i32,
    reference_audio: *const f32,
    reference_audio_len: i32,
    reference_sample_rate: i32,
    reference_text: Text,
    num_steps: i32,
    extra: Text,
    phoneme_codepoints: *const i32,
    phoneme_codepoints_lens: *const i32,
    phoneme_codepoints_num_sentences: i32,
    tokens: *const Text,
    tokens_lens: *const i32,
    tokens_num_sentences: i32,
}

/// Something that only the library knows the inside of.
#[repr(C)]
struct Hidden {
    _inside: [u8; 0],
}
type Handle = *const Hidden;

type Progress = unsafe extern "C" fn(*const f32, i32, f32, *mut c_void) -> i32;

/// Looks the functions up by name. Their types are the ones of the header.
macro_rules! functions {
    ($($field:ident = $name:literal ($($arg:ty),*) $(-> $out:ty)?;)*) => {
        #[derive(Clone, Copy)]
        struct Functions {
            $($field: unsafe extern "C" fn($($arg),*) $(-> $out)?,)*
        }

        impl Functions {
            /// # Safety
            /// `library` must come from `dlopen`, and be sherpa-onnx of this `VERSION`.
            unsafe fn find(library: *mut c_void) -> Result<Functions> {
                Ok(Functions {
                    $($field: {
                        // SAFETY: the library is open, and stays so for ever.
                        let found = unsafe { symbol(library, $name) }?;
                        // SAFETY: the function of this name has this type in the header.
                        unsafe {
                            std::mem::transmute::<
                                NonNull<c_void>,
                                unsafe extern "C" fn($($arg),*) $(-> $out)?,
                            >(found)
                        }
                    },)*
                })
            }
        }
    };
}

functions! {
    make_listener = c"SherpaOnnxCreateOfflineRecognizer" (*const ListenerConfig) -> Handle;
    drop_listener = c"SherpaOnnxDestroyOfflineRecognizer" (Handle);
    make_stream = c"SherpaOnnxCreateOfflineStream" (Handle) -> Handle;
    drop_stream = c"SherpaOnnxDestroyOfflineStream" (Handle);
    give_stream = c"SherpaOnnxAcceptWaveformOffline" (Handle, i32, *const f32, i32);
    decode = c"SherpaOnnxDecodeOfflineStream" (Handle, Handle);
    result = c"SherpaOnnxGetOfflineStreamResult" (Handle) -> *const Heard;
    drop_result = c"SherpaOnnxDestroyOfflineRecognizerResult" (*const Heard);
    make_pauses = c"SherpaOnnxCreateVoiceActivityDetector" (*const PausesConfig, f32) -> Handle;
    drop_pauses = c"SherpaOnnxDestroyVoiceActivityDetector" (Handle);
    give_pauses = c"SherpaOnnxVoiceActivityDetectorAcceptWaveform" (Handle, *const f32, i32);
    no_segment = c"SherpaOnnxVoiceActivityDetectorEmpty" (Handle) -> i32;
    speech_now = c"SherpaOnnxVoiceActivityDetectorDetected" (Handle) -> i32;
    first_segment = c"SherpaOnnxVoiceActivityDetectorFront" (Handle) -> *const Segment;
    drop_segment = c"SherpaOnnxDestroySpeechSegment" (*const Segment);
    pop_segment = c"SherpaOnnxVoiceActivityDetectorPop" (Handle);
    flush_pauses = c"SherpaOnnxVoiceActivityDetectorFlush" (Handle);
    make_speaker = c"SherpaOnnxCreateOfflineTts" (*const SpeakerConfig) -> Handle;
    drop_speaker = c"SherpaOnnxDestroyOfflineTts" (Handle);
    generate = c"SherpaOnnxOfflineTtsGenerateWithConfig"
        (Handle, Text, *const Manner, Option<Progress>, *mut c_void) -> *const Audio;
    drop_audio = c"SherpaOnnxDestroyOfflineTtsGeneratedAudio" (*const Audio);
}

/// # Safety
/// `library` must come from `dlopen` and still be open.
unsafe fn symbol(library: *mut c_void, name: &CStr) -> Result<NonNull<c_void>> {
    // SAFETY: the library is open, and the name ends with a zero.
    let found = unsafe { libc::dlsym(library, name.as_ptr()) };
    NonNull::new(found).with_context(|| format!("{} is missing in it", name.to_string_lossy()))
}

/// Why the last `dlopen` failed.
fn trouble() -> String {
    // SAFETY: returns null or a text that is good until the next call from this thread.
    let text = unsafe { libc::dlerror() };
    if text.is_null() {
        return "no reason given".into();
    }
    // SAFETY: not null, and it ends with a zero.
    unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned()
}

/// The open library. It is never closed: its threads may outlive every use of it.
#[derive(Clone, Copy)]
pub struct Sherpa(Functions);

impl Sherpa {
    /// `folder` holds both of its files. The second one is found from the first.
    pub fn open(folder: &Path) -> Result<Sherpa> {
        let path = text(folder.join("libsherpa-onnx-c-api.so"))?;
        // SAFETY: the path ends with a zero. Whoever installed the file answers for what runs when
        // it is opened: its checksum was compared then.
        let library = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        ensure!(!library.is_null(), "the voice library can't be opened: {}", trouble());
        // SAFETY: the library is open.
        let version = unsafe { symbol(library, c"SherpaOnnxGetVersionStr") }?;
        // SAFETY: this function has had this type in every version.
        let version = unsafe {
            std::mem::transmute::<NonNull<c_void>, unsafe extern "C" fn() -> Text>(version)
        };
        // SAFETY: it takes nothing, and returns a fixed text or null.
        let version = unsafe { read(version()) };
        ensure!(version == VERSION, "the voice library is version \"{version}\", not {VERSION}");
        // SAFETY: it is open, and of the right version.
        Ok(Sherpa(unsafe { Functions::find(library) }?))
    }

    /// Finds speech between silence. A segment ends after `pause` seconds without speech, and is
    /// cut if it gets longer than `longest`.
    pub fn pauses(&self, model: &Path, pause: f32, longest: f32) -> Result<Pauses> {
        let model = file(model)?;
        let config = PausesConfig {
            silero: SileroConfig {
                model: model.as_ptr(),
                threshold: 0.5,
                min_silence_duration: pause,
                min_speech_duration: 0.1,
                window_size: Pauses::WINDOW as i32,
                max_speech_duration: longest,
            },
            sample_rate: HEARING_RATE,
            num_threads: 1,
            provider: c"cpu".as_ptr(),
            debug: 0,
            ten: [0; 4],
        };
        // SAFETY: the texts in `config` live until the end of this function, and it copies them.
        let handle = unsafe { (self.0.make_pauses)(&config, longest + 10.0) };
        ensure!(!handle.is_null(), "the model that finds pauses can't be loaded");
        Ok(Pauses { handle, library: self.0 })
    }

    /// `folder` holds the Moonshine model, which knows English.
    pub fn listener(&self, folder: &Path) -> Result<Listener> {
        let encoder = file(&folder.join("encoder_model.ort"))?;
        let decoder = file(&folder.join("decoder_model_merged.ort"))?;
        let moonshine = MoonshineConfig {
            preprocessor: null(),
            encoder: encoder.as_ptr(),
            uncached_decoder: null(),
            cached_decoder: null(),
            merged_decoder: decoder.as_ptr(),
        };
        self.listen_with(folder, moonshine, null())
    }

    /// `folder` holds the Omnilingual model, which knows most languages, and finds out which it is.
    pub fn listener_to_all(&self, folder: &Path) -> Result<Listener> {
        let model = file(&folder.join("model.int8.onnx"))?;
        let moonshine = MoonshineConfig {
            preprocessor: null(),
            encoder: null(),
            uncached_decoder: null(),
            cached_decoder: null(),
            merged_decoder: null(),
        };
        self.listen_with(folder, moonshine, model.as_ptr())
    }

    /// One of both models is given, by texts that live until this returns.
    fn listen_with(
        &self,
        folder: &Path,
        moonshine: MoonshineConfig,
        omnilingual: Text,
    ) -> Result<Listener> {
        let tokens = file(&folder.join("tokens.txt"))?;
        let config = ListenerConfig {
            sample_rate: HEARING_RATE,
            feature_dim: 80,
            model: ListenerModel {
                transducer_to_tdnn: [0; 12],
                tokens: tokens.as_ptr(),
                num_threads: threads(),
                debug: 0,
                provider: c"cpu".as_ptr(),
                model_type: null(),
                modeling_unit: null(),
                bpe_vocab: null(),
                telespeech_ctc: null(),
                sense_voice: [0; 3],
                moonshine,
                fire_red_asr_to_wenet_ctc: [0; 10],
                omnilingual,
                medasr_to_kaldi: [0; 27],
            },
            lm: [0; 2],
            decoding_method: c"greedy_search".as_ptr(),
            max_active_paths: 0,
            hotwords_to_ctc_fst: [0; 10],
        };
        // SAFETY: the texts in `config` live until the end of this function, and it copies them.
        let handle = unsafe { (self.0.make_listener)(&config) };
        ensure!(!handle.is_null(), "the listening model can't be loaded");
        Ok(Listener { handle, library: self.0 })
    }

    /// `folder` holds the Supertonic model.
    pub fn speaker(&self, folder: &Path) -> Result<Speaker> {
        let names = [
            "duration_predictor.int8.onnx",
            "text_encoder.int8.onnx",
            "vector_estimator.int8.onnx",
            "vocoder.int8.onnx",
            "tts.json",
            "unicode_indexer.bin",
            "voice.bin",
        ];
        let paths = names.iter().map(|name| file(&folder.join(name)));
        let paths = paths.collect::<Result<Vec<CString>>>()?;
        let config = SpeakerConfig {
            model: SpeakerModel {
                vits: [0; 7],
                num_threads: threads(),
                debug: 0,
                provider: c"cpu".as_ptr(),
                matcha_to_pocket: [0; 37],
                supertonic: SupertonicConfig {
                    duration_predictor: paths[0].as_ptr(),
                    text_encoder: paths[1].as_ptr(),
                    vector_estimator: paths[2].as_ptr(),
                    vocoder: paths[3].as_ptr(),
                    tts_json: paths[4].as_ptr(),
                    unicode_indexer: paths[5].as_ptr(),
                    voice_style: paths[6].as_ptr(),
                },
            },
            rule_fsts: null(),
            max_num_sentences: 1,
            rule_fars: null(),
            silence_scale: 0.2,
        };
        // SAFETY: the texts in `config` live until the end of this function, and it copies them.
        let handle = unsafe { (self.0.make_speaker)(&config) };
        ensure!(!handle.is_null(), "the speaking model can't be loaded");
        Ok(Speaker { handle, library: self.0 })
    }
}

/// More than four threads gain little.
fn threads() -> i32 {
    std::thread::available_parallelism().map_or(2, |count| count.get().min(4) as i32)
}

fn text(path: impl AsRef<Path>) -> Result<CString> {
    CString::new(path.as_ref().as_os_str().as_bytes()).context("a path with a zero in it")
}

/// The library may end the whole program over a missing file. Better to look first.
fn file(path: &Path) -> Result<CString> {
    if !path.is_file() {
        bail!("{} is missing", path.display());
    }
    text(path)
}

/// # Safety
/// `text` must be null or end with a zero.
unsafe fn read(text: Text) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: not null, and the caller promises the rest.
    unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned()
}

/// Tells speech from silence.
pub struct Pauses {
    handle: Handle,
    library: Functions,
}

// SAFETY: the detector isn't bound to the thread that made it, and has one owner.
unsafe impl Send for Pauses {}

impl Pauses {
    /// It takes so many samples at a time.
    pub const WINDOW: usize = 512;

    /// The next `WINDOW` samples, from -1 to 1. Says whether somebody speaks.
    pub fn hear(&mut self, samples: &[f32; Pauses::WINDOW]) -> bool {
        // SAFETY: the handle is good until dropped, and the samples are only read during the call.
        unsafe {
            (self.library.give_pauses)(self.handle, samples.as_ptr(), Pauses::WINDOW as i32);
            (self.library.speech_now)(self.handle) != 0
        }
    }

    /// Everything was heard: what is being said ends here.
    pub fn finish(&mut self) {
        // SAFETY: the handle is good until dropped.
        unsafe { (self.library.flush_pauses)(self.handle) }
    }

    /// The next stretch of speech that is over, counted in samples from the beginning.
    pub fn next(&mut self) -> Option<std::ops::Range<usize>> {
        // SAFETY: the handle is good until dropped. The segment is ours, is read before it is given
        // back, and isn't used after.
        unsafe {
            if (self.library.no_segment)(self.handle) != 0 {
                return None;
            }
            let segment = (self.library.first_segment)(self.handle);
            let place = segment.as_ref().map(|segment| (segment.start, segment.n));
            if !segment.is_null() {
                (self.library.drop_segment)(segment);
            }
            (self.library.pop_segment)(self.handle);
            let (start, count) = place?;
            let start = usize::try_from(start).ok()?;
            Some(start..start + usize::try_from(count).ok()?)
        }
    }
}

impl Drop for Pauses {
    fn drop(&mut self) {
        // SAFETY: ours, and nobody uses it any more.
        unsafe { (self.library.drop_pauses)(self.handle) }
    }
}

/// Turns speech into text.
pub struct Listener {
    handle: Handle,
    library: Functions,
}

// SAFETY: the recognizer isn't bound to the thread that made it, and has one owner.
unsafe impl Send for Listener {}

impl Listener {
    /// The words in these samples, from -1 to 1, at `HEARING_RATE`.
    pub fn words(&mut self, samples: &[f32]) -> Result<String> {
        let count = i32::try_from(samples.len()).context("too much to listen to at once")?;
        // SAFETY: the recognizer is good until dropped. The stream and the result are ours: each is
        // checked, used only here and given back once. The samples are copied during the call.
        unsafe {
            let stream = (self.library.make_stream)(self.handle);
            ensure!(!stream.is_null(), "the listening model doesn't listen");
            (self.library.give_stream)(stream, HEARING_RATE, samples.as_ptr(), count);
            (self.library.decode)(self.handle, stream);
            let result = (self.library.result)(stream);
            let words = result.as_ref().map(|result| read(result.text));
            if !result.is_null() {
                (self.library.drop_result)(result);
            }
            (self.library.drop_stream)(stream);
            words.context("the listening model gave no answer")
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // SAFETY: ours, and nobody uses it any more.
        unsafe { (self.library.drop_listener)(self.handle) }
    }
}

/// How a sentence is spoken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    /// Which of the model's voices, from 0.
    pub voice: i32,
    /// 1 is the usual speed, less is slower.
    pub speed: f32,
}

/// Turns text into speech.
pub struct Speaker {
    handle: Handle,
    library: Functions,
}

// SAFETY: the engine isn't bound to the thread that made it, and has one owner.
unsafe impl Send for Speaker {}

impl Speaker {
    /// The sound of this sentence, from -1 to 1, and its samples a second. `language` is a code of
    /// two letters. While `go_on` says no, it stops where it can and the sound is incomplete.
    pub fn sound(
        &mut self,
        sentence: &str,
        language: &str,
        style: Style,
        go_on: &dyn Fn() -> bool,
    ) -> Result<(Vec<f32>, u32)> {
        unsafe extern "C" fn ask(_: *const f32, _: i32, _: f32, go_on: *mut c_void) -> i32 {
            // SAFETY: `generate` passes on what it was given below, and only until it returns.
            let go_on = unsafe { &*go_on.cast::<&dyn Fn() -> bool>() };
            i32::from(go_on())
        }
        let sentence = CString::new(sentence).context("a text with a zero in it")?;
        let extra = CString::new(serde_json::json!({ "lang": language }).to_string())?;
        let manner = Manner {
            silence_scale: 0.2,
            speed: style.speed,
            sid: style.voice,
            reference_audio: null(),
            reference_audio_len: 0,
            reference_sample_rate: 0,
            reference_text: null(),
            num_steps: STEPS,
            extra: extra.as_ptr(),
            phoneme_codepoints: null(),
            phoneme_codepoints_lens: null(),
            phoneme_codepoints_num_sentences: 0,
            tokens: null(),
            tokens_lens: null(),
            tokens_num_sentences: 0,
        };
        let arg = (&raw const go_on).cast_mut().cast::<c_void>();
        // SAFETY: the engine is good until dropped. The texts and `go_on` live longer than the
        // call, and `ask` only reads through `arg`. The audio is ours: it is checked, copied and
        // given back once.
        unsafe {
            let audio =
                (self.library.generate)(self.handle, sentence.as_ptr(), &manner, Some(ask), arg);
            let Some(Audio { samples, n, sample_rate }) = audio.as_ref() else {
                bail!("the speaking model made no sound");
            };
            let sound = match usize::try_from(*n) {
                Ok(count) if count > 0 && !samples.is_null() => {
                    std::slice::from_raw_parts(*samples, count).to_vec()
                }
                _ => Vec::new(),
            };
            let rate = u32::try_from(*sample_rate).unwrap_or(0);
            (self.library.drop_audio)(audio);
            ensure!(sound.is_empty() || rate > 0, "the speaking model made no proper sound");
            Ok((sound, rate))
        }
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        // SAFETY: ours, and nobody uses it any more.
        unsafe { (self.library.drop_speaker)(self.handle) }
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use std::mem::{offset_of, size_of};

    use super::*;

    /// The numbers come from the header of version 2.0.4, by way of tools/voice/layout.c.
    #[test]
    fn structs_are_laid_out_as_in_the_header() {
        macro_rules! layout {
            ($type:ident $size:literal: $($field:ident $at:literal),*) => {
                assert_eq!(size_of::<$type>(), $size, stringify!($type));
                $(assert_eq!(offset_of!($type, $field), $at, stringify!($type.$field));)*
            };
        }
        layout!(MoonshineConfig 40: preprocessor 0, encoder 8, uncached_decoder 16,
            cached_decoder 24, merged_decoder 32);
        layout!(ListenerModel 520: transducer_to_tdnn 0, tokens 96, num_threads 104, debug 108,
            provider 112, model_type 120, modeling_unit 128, bpe_vocab 136, telespeech_ctc 144,
            sense_voice 152, moonshine 176, fire_red_asr_to_wenet_ctc 216, omnilingual 296,
            medasr_to_kaldi 304);
        layout!(ListenerConfig 640: sample_rate 0, feature_dim 4, model 8, lm 528,
            decoding_method 544, max_active_paths 552, hotwords_to_ctc_fst 560);
        // 128 in the header: only the beginning is declared here.
        layout!(Heard 8: text 0);
        layout!(SileroConfig 32: model 0, threshold 8, min_silence_duration 12,
            min_speech_duration 16, window_size 20, max_speech_duration 24);
        layout!(PausesConfig 88: silero 0, sample_rate 32, num_threads 36, provider 40, debug 48,
            ten 56);
        layout!(Segment 24: start 0, samples 8, n 16);
        layout!(SupertonicConfig 56: duration_predictor 0, text_encoder 8, vector_estimator 16,
            vocoder 24, tts_json 32, unicode_indexer 40, voice_style 48);
        layout!(SpeakerModel 424: vits 0, num_threads 56, debug 60, provider 64,
            matcha_to_pocket 72, supertonic 368);
        layout!(SpeakerConfig 456: model 0, rule_fsts 424, max_num_sentences 432, rule_fars 440,
            silence_scale 448);
        layout!(Audio 16: samples 0, n 8, sample_rate 12);
        layout!(Manner 104: silence_scale 0, speed 4, sid 8, reference_audio 16,
            reference_audio_len 24, reference_sample_rate 28, reference_text 32, num_steps 40,
            extra 48, phoneme_codepoints 56, phoneme_codepoints_lens 64,
            phoneme_codepoints_num_sentences 72, tokens 80, tokens_lens 88,
            tokens_num_sentences 96);
    }

    #[test]
    fn without_the_library_there_is_a_plain_error() {
        let error = Sherpa::open(Path::new("/nonexistent")).err().unwrap();
        assert!(format!("{error:#}").contains("can't be opened"), "{error:#}");
    }
}
