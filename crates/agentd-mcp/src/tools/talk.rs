use super::{Output, SOUNDS, SayArgs, SpeakArgs, Tools, sound_tag};
impl Tools {
    pub async fn speak(&self, args: SpeakArgs) -> Output {
        let voice = self.voice();
        let Some(speaker) = voice.speaker.clone() else {
            return Output::fail(
                "this robot has no speaker configured. Set [tts] play to a command that reads PCM on stdin (see docs/voice.md)",
            );
        };
        let text = args.text.trim().to_owned();
        if text.is_empty() {
            return Output::fail("there is nothing to say");
        }
        match speaker.say(voice.tts.as_ref(), text).await {
            Ok(spoken) => Output::ok(format!("said it: {} bytes, {} ms", spoken.bytes, spoken.took.as_millis())),
            Err(error) => Output::fail(format!("could not speak: {error}")),
        }
    }
    pub fn say(&self, args: SayArgs) -> Output {
        match sound_tag(&args.tag) {
            None => Output::fail(format!("no sound `{}`. The bank is: {}", args.tag, SOUNDS.join(", "))),
            Some(tag) => match self.duck.say(tag) {
                Ok(()) => Output::ok(format!("played `{}`", tag.as_str())),
                Err(error) => Output::fail(format!("could not play a sound: {error}")),
            },
        }
    }
}
