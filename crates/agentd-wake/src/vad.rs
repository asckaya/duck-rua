//! Where a sentence ends.
//!
//! The ears decide *when* somebody is talking to the duck; this decides *how much* of what
//! followed is the sentence. It is silero-vad through `sherpa-onnx`, sampled at the same 16 kHz
//! as the spotter, so one microphone stream feeds both.

use std::path::Path;

use sherpa_onnx::{VadModelConfig, VoiceActivityDetector};

use crate::SAMPLE_RATE;

/// A voice activity detector that hands back one finished sentence at a time.
pub struct Detector {
    vad: VoiceActivityDetector,
}

impl Detector {
    /// Open the model, and refuse a threshold that would make it answer nothing or everything.
    ///
    /// `min_silence` is how long a pause has to last before the sentence is judged over;
    /// `min_speech` discards coughs and door slams; `max_speech` cuts a monologue.
    pub fn open(
        model: &Path,
        threshold: f32,
        min_silence: f32,
        min_speech: f32,
        max_speech: f32,
    ) -> Result<Self, String> {
        if !(0.0..=1.0).contains(&threshold) {
            return Err(format!(
                "a vad threshold is a probability between 0 and 1, not {threshold}"
            ));
        }
        if min_speech >= max_speech {
            return Err(format!(
                "a sentence cannot be shorter than {min_speech} s and at most {max_speech} s"
            ));
        }
        if !model.is_file() {
            return Err(format!(
                "the vad model is not a file: {}. It is silero_vad.onnx, from the sherpa-onnx \
                 asr-models release",
                model.display()
            ));
        }

        let config = VadModelConfig {
            silero_vad: sherpa_onnx::SileroVadModelConfig {
                model: Some(model.display().to_string()),
                threshold,
                min_silence_duration: min_silence,
                min_speech_duration: min_speech,
                window_size: 512,
                max_speech_duration: max_speech,
            },
            sample_rate: SAMPLE_RATE,
            num_threads: 1,
            provider: None,
            debug: false,
            ..VadModelConfig::default()
        };
        // The buffer holds the longest sentence plus the window it is still deciding about.
        let vad = VoiceActivityDetector::create(&config, max_speech + 1.0)
            .ok_or_else(|| format!("sherpa-onnx could not open {}", model.display()))?;

        Ok(Self { vad })
    }

    /// Feed the next chunk; hand back the sentence when it has just ended.
    pub fn feed(&mut self, samples: &[f32]) -> Option<Vec<f32>> {
        self.feed_from(samples).map(|(_, sentence)| sentence)
    }

    /// Same, with where the sentence began, counted in samples of input since the last reset.
    ///
    /// A sentence that starts at zero began before the caller started feeding — the wake word
    /// trailing into the detector — and is not the question.
    pub fn feed_from(&mut self, samples: &[f32]) -> Option<(i64, Vec<f32>)> {
        self.vad.accept_waveform(samples);
        let front = self.vad.front()?;
        let started = front.start();
        let sentence = front.samples().to_vec();
        self.vad.pop();
        (!sentence.is_empty()).then_some((started, sentence))
    }

    /// End of recording: whatever is still in flight is a sentence too.
    pub fn flush(&mut self) -> Option<Vec<f32>> {
        self.vad.flush();
        self.take()
    }

    /// Forget whatever was in flight, so the next turn starts clean.
    pub fn reset(&mut self) {
        self.vad.reset();
    }

    /// True while somebody is mid-sentence.
    pub fn speaking(&self) -> bool {
        self.vad.detected()
    }

    fn take(&mut self) -> Option<Vec<f32>> {
        let samples = self.vad.front()?.samples().to_vec();
        self.vad.pop();
        (!samples.is_empty()).then_some(samples)
    }
}

impl std::fmt::Debug for Detector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Detector")
            .field("sample_rate", &SAMPLE_RATE)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn missing() -> &'static Path {
        Path::new("/nonexistent/silero_vad.onnx")
    }

    #[test]
    fn a_missing_model_names_the_file_it_wanted() {
        let error = Detector::open(missing(), 0.5, 0.5, 0.25, 8.0).expect_err("no model");
        assert!(error.contains("/nonexistent/silero_vad.onnx"), "{error}");
    }

    #[test]
    fn a_threshold_outside_zero_and_one_is_refused_first() {
        let error = Detector::open(missing(), 1.5, 0.5, 0.25, 8.0).expect_err("bad threshold");
        assert!(error.contains("between 0 and 1"), "{error}");
    }

    #[test]
    fn a_sentence_cannot_be_longer_than_it_is_short() {
        let error = Detector::open(missing(), 0.5, 0.5, 9.0, 8.0).expect_err("bad lengths");
        assert!(error.contains("shorter than 9"), "{error}");
    }
}
