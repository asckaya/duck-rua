pub mod vad;

use std::path::Path;

use sherpa_onnx::{KeywordSpotter, KeywordSpotterConfig, OnlineModelConfig, OnlineStream, OnlineTransducerModelConfig};

const ENCODER: &str = "encoder.onnx";
const DECODER: &str = "decoder.onnx";
const JOINER: &str = "joiner.onnx";
const TOKENS: &str = "tokens.txt";

pub struct Ears {
    spotter: KeywordSpotter,
    stream: OnlineStream,
    words: Vec<String>,
    heard: usize,
    pub stats: Stats,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    pub fed_samples: usize,
    pub accepts: usize,
    pub accept_ns: u128,
    pub decodes: usize,
    pub decode_ns: u128,
}

impl std::fmt::Debug for Ears {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ears").field("words", &self.words).field("samples", &self.heard).finish()
    }
}

impl Ears {
    pub fn open(model: &Path, keywords: &str, threshold: f32, score: f32, threads: i32) -> Result<Self, String> {
        let file = |name: &str| {
            let path = model.join(name);
            if path.is_file() {
                Ok(path.display().to_string())
            } else {
                Err(format!("the keyword spotter needs {} in {}", name, model.display()))
            }
        };

        let words = labels(keywords);
        if words.is_empty() {
            return Err("no keywords: each line is `x iǎo y ā @小鸭`".to_owned());
        }

        let config = KeywordSpotterConfig {
            model_config: OnlineModelConfig {
                transducer: OnlineTransducerModelConfig {
                    encoder: Some(file(ENCODER)?),
                    decoder: Some(file(DECODER)?),
                    joiner: Some(file(JOINER)?),
                },
                tokens: Some(file(TOKENS)?),
                num_threads: threads,
                ..OnlineModelConfig::default()
            },
            keywords_buf: Some(keywords.to_owned()),
            keywords_score: score,
            keywords_threshold: threshold,
            ..KeywordSpotterConfig::default()
        };

        let spotter = KeywordSpotter::create(&config)
            .ok_or_else(|| format!("sherpa-onnx refused the models in {}", model.display()))?;
        let stream = spotter.create_stream();
        Ok(Self { spotter, stream, words, heard: 0, stats: Stats::default() })
    }

    pub fn words(&self) -> &[String] {
        &self.words
    }

    pub fn heard(&self) -> usize {
        self.heard
    }

    pub fn listen_all(&mut self, samples: &[f32]) -> Option<(String, f64)> {
        const TRAILING: usize = SAMPLE_RATE as usize / 2;
        let mut padded = Vec::with_capacity(samples.len() + TRAILING);
        padded.extend_from_slice(samples);
        padded.resize(samples.len() + TRAILING, 0.0);

        let mut at = 0;
        while at < padded.len() {
            let end = (at + CHUNK).min(padded.len());
            if let Some(word) = self.listen(&padded[at..end]) {
                return Some((word, at.min(samples.len()) as f64 / f64::from(SAMPLE_RATE)));
            }
            at = end;
        }
        None
    }

    pub fn listen(&mut self, samples: &[f32]) -> Option<String> {
        if samples.is_empty() {
            return None;
        }
        let started = std::time::Instant::now();
        self.stream.accept_waveform(SAMPLE_RATE, samples);
        self.stats.fed_samples += samples.len();
        self.stats.accepts += 1;
        self.stats.accept_ns += started.elapsed().as_nanos();
        self.heard += samples.len();

        let mut hit = None;
        let mut steps = 0usize;
        while self.spotter.is_ready(&self.stream) {
            steps += 1;
            if steps > MAX_STEPS {
                break;
            }
            let step = std::time::Instant::now();
            self.spotter.decode(&self.stream);
            self.stats.decode_ns += step.elapsed().as_nanos();
            self.stats.decodes += 1;
            if let Some(result) = self.spotter.get_result(&self.stream)
                && !result.keyword.is_empty()
            {
                hit = Some(result.keyword);
                self.spotter.reset(&self.stream);
            }
        }
        hit
    }
}

pub fn labels(keywords: &str) -> Vec<String> {
    keywords
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| match line.rsplit_once('@') {
            Some((_, label)) => label.trim().to_owned(),
            None => line.to_owned(),
        })
        .collect()
}

pub fn read_wav(path: &Path) -> Result<(Vec<f32>, i32), String> {
    let name = path.to_str().ok_or_else(|| format!("{} is not a path a WAV reader can open", path.display()))?;
    let wave = sherpa_onnx::Wave::read(name).ok_or_else(|| format!("{} is not a WAV file", path.display()))?;
    Ok((wave.samples().to_vec(), wave.sample_rate()))
}

pub const SAMPLE_RATE: i32 = 16_000;

pub const CHUNK: usize = SAMPLE_RATE as usize / 10;

const MAX_STEPS: usize = 32;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_come_from_the_at_sign() {
        let text = "x iǎo y ā @小鸭\n# a comment\n\nn ǐ h ǎo @你好\nplain line\n";
        assert_eq!(labels(text), vec!["小鸭", "你好", "plain line"]);
    }

    #[test]
    fn opening_without_models_says_which_file_is_missing() {
        let error = Ears::open(Path::new("/nonexistent/kws"), "x iǎo @小鸭", 0.25, 1.0, 2)
            .expect_err("an empty directory cannot make a spotter");
        assert!(error.contains("encoder.onnx"), "{error}");
        assert!(error.contains("/nonexistent/kws"), "{error}");
    }

    #[test]
    fn no_keywords_is_refused_before_the_models_are_read() {
        let error = Ears::open(Path::new("/nonexistent/kws"), "\n# nothing\n", 0.25, 1.0, 2).expect_err("no keywords");
        assert!(error.contains("no keywords"), "{error}");
    }
}
