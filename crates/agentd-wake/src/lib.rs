//! The duck's ears when nobody is looking at a screen.
//!
//! A wake word is a syllable sequence and nothing else: a 5 MB zipformer, trained on thousands of
//! hours of Mandarin, decoding each 100 ms frame against one constrained path. That is why it is
//! cheap enough to run always — this is a model built for keyword spotting, not a general
//! recogniser being asked to notice a word inside its output.
//!
//! The keyword itself is written the way the model was trained, in pinyin syllables:
//!
//! ```text
//! x iǎo y ā @小鸭
//! ```
//!
//! `@` is the label reported back on a hit, so the text a person sees is not the pinyin. A
//! syllable the model has never seen is a syllable the file must not contain — the failure is
//! `keywords.txt` silently matching nothing.
//!
//! Everything here is synchronous and single-threaded: one stream, one caller, one microphone.
//! The caller owns the audio and the policy (how long to listen after a hit, when to stop); this
//! type only answers "did those samples contain the word".

pub mod vad;

use std::path::Path;

use sherpa_onnx::{
    KeywordSpotter, KeywordSpotterConfig, OnlineModelConfig, OnlineStream,
    OnlineTransducerModelConfig,
};

/// The four files a keyword spotter needs, by the names this workspace gives them.
///
/// The names `encoder`/`decoder`/`joiner`/`tokens` are what a person reads when they `ls` the
/// directory on the duck; the epoch numbers in the upstream filenames say which checkpoint was
/// exported, which is history, not configuration.
const ENCODER: &str = "encoder.onnx";
const DECODER: &str = "decoder.onnx";
const JOINER: &str = "joiner.onnx";
const TOKENS: &str = "tokens.txt";

/// A keyword spotter with one open stream, fed 16 kHz mono samples.
pub struct Ears {
    spotter: KeywordSpotter,
    stream: OnlineStream,
    words: Vec<String>,
    heard: usize,
    /// What the session has cost so far: how much audio went in, how many decode steps it turned
    /// into, and how much wall clock those steps took. A caller that prints them can tell "the
    /// model decodes too often" from "the reader spins".
    pub stats: Stats,
}

/// Counters, not state: they exist to be printed.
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
        f.debug_struct("Ears")
            .field("words", &self.words)
            .field("samples", &self.heard)
            .finish()
    }
}

impl Ears {
    /// Open `model` (a directory of the four files) and listen for `keywords`.
    ///
    /// `keywords` is the file's text: one syllable sequence per line, `@label` at the end. A
    /// `threshold` below about 0.2 starts hearing the word in ordinary conversation; above about
    /// 0.4 it stops hearing it at all. `score` rewards a path that matched exactly and is how a
    /// longer phrase is kept from being beaten by a shorter one inside it.
    pub fn open(
        model: &Path,
        keywords: &str,
        threshold: f32,
        score: f32,
        threads: i32,
    ) -> Result<Self, String> {
        let file = |name: &str| {
            let path = model.join(name);
            if path.is_file() {
                Ok(path.display().to_string())
            } else {
                Err(format!(
                    "the keyword spotter needs {} in {}",
                    name,
                    model.display()
                ))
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
        Ok(Self {
            spotter,
            stream,
            words,
            heard: 0,
            stats: Stats::default(),
        })
    }

    /// The labels this ear is listening for.
    pub fn words(&self) -> &[String] {
        &self.words
    }

    /// How many samples have gone past, for a caller that wants to say "listening".
    pub fn heard(&self) -> usize {
        self.heard
    }

    /// Feed a whole recording, in the chunks a microphone would deliver.
    ///
    /// Returns the label and the second it was heard at. The decoder reports positions relative
    /// to the frames it has decoded, so the audio goes in in the chunks a microphone would
    /// deliver; one eight-second call would timestamp every hit the same.
    pub fn listen_all(&mut self, samples: &[f32]) -> Option<(String, f64)> {
        // The encoder decides a frame once it has the frames after it, so a recording that ends
        // on the word leaves its last frames undecoded. Half a second of silence completes them,
        // as a live microphone's silence does.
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

    /// Feed 16 kHz mono samples; return the label of a keyword that ended inside them.
    ///
    /// A hit resets the stream: without that, the same utterance keeps matching for as long as
    /// its tail is still inside the decoder's left context, and a single "小鸭" wakes the duck
    /// several times in a row.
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
            // `is_ready` means "there are frames for one more decode step". A stream that keeps
            // saying so after the step is a stream that is not absorbing them, and this loop
            // would then eat a whole core until the next chunk arrives — which on a duck with a
            // battery is the difference between listening and cooking. Ten chunks is already
            // more than one call can legitimately need.
            steps += 1;
            if steps > MAX_STEPS {
                break;
            }
            let step = std::time::Instant::now();
            self.spotter.decode(&self.stream);
            self.stats.decode_ns += step.elapsed().as_nanos();
            self.stats.decodes += 1;
            // `get_result` answers every frame; the empty keyword is "nothing yet", which is the
            // difference between a quiet microphone and a detection.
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

/// The labels in a keywords file: one syllable sequence per line, `@label` at the end.
///
/// A line with no `@` is its own label, which is what a file of plain phrases gets.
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

/// Read a WAV file as samples and say what rate they are at.
///
/// No resampling: the samples come back at the rate they were stored at, and a caller with a
/// 24 kHz file gets an error naming the command that produces a 16 kHz one.
pub fn read_wav(path: &Path) -> Result<(Vec<f32>, i32), String> {
    let name = path
        .to_str()
        .ok_or_else(|| format!("{} is not a path a WAV reader can open", path.display()))?;
    let wave = sherpa_onnx::Wave::read(name)
        .ok_or_else(|| format!("{} is not a WAV file", path.display()))?;
    Ok((wave.samples().to_vec(), wave.sample_rate()))
}

/// What the models were trained on and what `arecord` must be asked for.
pub const SAMPLE_RATE: i32 = 16_000;

/// Samples per call. 100 ms is the frame the encoder was trained at: shorter chunks waste
/// context, longer ones add latency to a word that is already over by the time it is decoded.
pub const CHUNK: usize = SAMPLE_RATE as usize / 10;

/// One `listen` call hands over a tenth of a second; more decode steps than frames is a loop
/// that will not end on its own.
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
        let error = Ears::open(Path::new("/nonexistent/kws"), "\n# nothing\n", 0.25, 1.0, 2)
            .expect_err("no keywords");
        assert!(error.contains("no keywords"), "{error}");
    }
}
