#![forbid(unsafe_code)]

pub mod audio_box;
pub mod display_audio;
pub mod helper_client;
pub mod pcm;
pub mod port;
pub mod spectrum;
pub mod vocal_onsets;

pub use audio_box::{
    AudioBox, AudioBoxState, AudioCacheSettings, AudioTrackChoice, LogLevel, audio_cache_name,
    index_file, index_name, legacy_accepted_streams, legacy_audio_track_choice, legacy_index_name,
};
pub use display_audio::{
    AudioPeakBuckets, AudioPeaksTooLong, AudioStore, DisplayAudio, SharedAudioCache,
    WaveformColumns, WaveformPeaks, audio_peaks, cached_audio_store, disk_audio_store,
    legacy_waveform, ram_audio_store,
};
pub use helper_client::HelperAudioClient;
pub use pcm::{
    AudioPcmSource, apply_legacy_volume, audio_scale_from_slider, playback_volume_from_slider,
};
pub use port::{
    AudioBlock, AudioFailure, AudioInfo, AudioStage, AudioTrack, BlockRead, DisplayAudioOpened,
    DisplayAudioPort, IndexRequest, MediaProbe, PcmChunk, PcmStream, SampleFormat, SourceError,
    SourceTimeline,
};
pub use spectrum::{
    AudioSpectrum, FrequencyPeaks, SPECTRUM_BACKGROUND_DEFAULT, SPECTRUM_DOUBLE_LENGTH,
    SPECTRUM_ECHO_DEFAULT, SPECTRUM_INNER_DEFAULT, SPECTRUM_LINE_LENGTH, SpectrumCurve,
    SpectrumLine, SpectrumTileEngine, legacy_fft, legacy_frequency_peaks, legacy_spectrum_line,
    legacy_spectrum_line_into, legacy_spectrum_palette,
};
pub use vocal_onsets::{
    ONSET_HOP_MS, ONSET_MAX_MS, ONSET_MIN_GAP_MS, ONSET_SNAP_WINDOW_MS, OnsetService,
    detect_vocal_onsets, snap_to_onset,
};
