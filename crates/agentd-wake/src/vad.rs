use std::path::Path;

use sherpa_onnx::{VadModelConfig, VoiceActivityDetector};

use crate::SAMPLE_RATE;

pub struct Detector {
    vad: VoiceActivityDetector,
}

impl Detector {
    pub fn open(
        model: &Path,
        threshold: f32,
        min_silence: f32,
        min_speech: f32,
        max_speech: f32,
    ) -> Result<Self, String> {
        if !(0.0..=1.0).contains(&threshold) {
            return Err(format!("a vad threshold is a probability between 0 and 1, not {threshold}"));
        }
        if min_speech >= max_speech {
            return Err(format!("a sentence cannot be shorter than {min_speech} s and at most {max_speech} s"));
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
        let vad = VoiceActivityDetector::create(&config, max_speech + 1.0)
            .ok_or_else(|| format!("sherpa-onnx could not open {}", model.display()))?;

        Ok(Self { vad })
    }

    pub fn feed_from(&mut self, samples: &[f32]) -> Option<(i64, Vec<f32>)> {
        self.vad.accept_waveform(samples);
        let front = self.vad.front()?;
        let started = front.start();
        let sentence = front.samples().to_vec();
        self.vad.pop();
        (!sentence.is_empty()).then_some((started, sentence))
    }

    pub fn flush(&mut self) -> Option<Vec<f32>> {
        self.vad.flush();
        self.take()
    }

    pub fn reset(&mut self) {
        self.vad.reset();
    }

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
        f.debug_struct("Detector").field("sample_rate", &SAMPLE_RATE).finish()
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
