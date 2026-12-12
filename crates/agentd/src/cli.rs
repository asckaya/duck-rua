//! The command line, kept apart from the work so the work stays testable.

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
use duck_ipc_proto::socket::ROBOT;

/// The duck's agent.
#[derive(Debug, Parser)]
#[command(
    name = "agentd",
    version,
    about = "Tools, skills and one binary for a MicroDuck",
    long_about = None,
    // A verb-first CLI reads like a sentence; clap's default of "usage: agentd [OPTIONS] <COMMAND>"
    // buries the verb.
    override_usage = "agentd <observe|where|step|goto|walk|act|stop|serve|think|wake|listen> [OPTIONS]"
)]
pub struct Cli {
    /// `robotd` socket. Defaults to the daemon's own path.
    #[arg(long, global = true, value_name = "PATH")]
    pub socket: Option<PathBuf>,

    /// `tofd` socket — the head's depth sensor is its own daemon on its own socket.
    ///
    /// Defaults to `/run/tofd/tof.sock`. It is not a path under the robot socket: `tofd` owns that
    /// socket's directory, and a duck without the sensor has no file there at all.
    #[arg(long, global = true, value_name = "PATH")]
    pub tof: Option<PathBuf>,

    /// `mapd` socket — the onboard map is its own daemon on its own socket.
    ///
    /// Defaults to `/run/mapd/map.sock`. A robot without `mapd` simply has no map frame.
    #[arg(long, global = true, value_name = "PATH")]
    pub map: Option<PathBuf>,

    /// Settings file. Defaults to `$XDG_CONFIG_HOME/agentd/agentd.toml`.
    #[arg(long, global = true, value_name = "FILE")]
    pub config: Option<PathBuf>,

    /// Log filter, as `tracing` directives (`info`, `agentd_core=debug`, `agentd=info,ipc=off`).
    /// Default: `RUST_LOG`, else `warn`. Logs go to stderr; stdout belongs to the answer.
    #[arg(long, global = true, value_name = "FILTER")]
    pub log: Option<String>,

    /// Log shape: `text` for a terminal, `json` for a collector.
    #[arg(long, global = true, value_enum, default_value_t = LogFormat::Text, value_name = "FORMAT")]
    pub log_format: LogFormat,

    #[command(subcommand)]
    pub command: Command,
}

/// How a log line is shaped.
#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub enum LogFormat {
    /// Human-readable, with a timestamp, coloured when stderr is a terminal.
    #[default]
    Text,
    /// One JSON object per line: for journald, a log collector, or `jq`.
    Json,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// What the robot is right now.
    ///
    /// One read: pose, pack, posture, who is driving, what it answers to, and whether a
    /// forward command would be accepted.
    Observe {
        /// Machine-readable JSON instead of a human summary.
        #[arg(long)]
        json: bool,
    },

    /// Just the pose, and which frame it is in.
    Where {
        /// `odom` (default) or `map`. The map frame survives reboots, but needs `mapd`.
        #[arg(long)]
        frame: Option<String>,
    },

    /// Move relative to where the duck is standing now: metres forward, metres left, radians to
    /// turn. This is the frame a person uses ("half a metre forward"), and it needs no map.
    Step {
        /// Metres along the way the duck is facing. Negative backs up.
        #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
        forward: f64,
        /// Metres to the duck's own left. Negative steps right.
        #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
        left: f64,
        /// Radians to turn, positive to the left, done before the walk.
        #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
        turn: f64,
        /// Give up after this many seconds.
        #[arg(long, default_value_t = 20.0)]
        timeout: f64,
    },

    /// Walk to a point in the odometry frame and report how close it got.
    Goto {
        /// Metres forward from the power-on pose.
        ///
        /// Negative coordinates are half the frame, so they cannot look like flags: without
        /// `allow_negative_numbers`, `agentd goto 0.2 -0.5` is a clap error and the duck never
        /// gets told to go left-behind.
        #[arg(allow_negative_numbers = true)]
        x: f64,
        /// Metres left from the power-on pose.
        #[arg(allow_negative_numbers = true)]
        y: f64,
        /// Final heading, radians. Omitted leaves the duck facing however it arrived.
        #[arg(long, value_name = "RAD", allow_negative_numbers = true)]
        yaw: Option<f64>,
        /// Give up after this many seconds. A walk with no end is not an instruction.
        ///
        /// `f64` to match `step`: the two commands differ in how the target is expressed, not in
        /// how long they may take, and "one takes an integer" is a distinction with no meaning.
        #[arg(long, default_value_t = 20.0, value_name = "SECS")]
        timeout: f64,
    },

    /// Hold a twist for a fixed time, and report how far the body actually went.
    ///
    /// The measurement, not the command: a duck told to walk 0.15 m/s and walking 0.04 is the
    /// difference between a skill-layer bug and a simulation that cannot deliver. Nothing in the
    /// agent fixes the second one, and a report that only echoed the command would hide it.
    Walk {
        /// Metres per second forward. Negative walks backwards.
        #[arg(long, default_value_t = 0.0)]
        vx: f64,
        /// Metres per second left.
        #[arg(long, default_value_t = 0.0)]
        vy: f64,
        /// Radians per second, positive turning left.
        #[arg(long, default_value_t = 0.0)]
        vyaw: f64,
        /// How long to hold it.
        #[arg(long, default_value_t = 4.0, value_name = "SECS")]
        seconds: f64,
    },

    /// Run a one-shot skill, by the name the daemon publishes.
    ///
    /// The list is read from `robot.policies`, never written here: skills are configuration now,
    /// and a name compiled into a binary goes stale the first time the duck is re-provisioned.
    Act {
        /// The skill, exactly as `observe` lists it.
        skill: String,
    },

    /// Stop now, without going through the agent loop.
    Stop,

    /// Expose the skills to somebody else: `--mcp` on stdio, or `--web` as a panel.
    ///
    /// The panel is the same tools with a picture next to them, plus whatever voice the
    /// browser has. Nothing is reimplemented there; it is a second face on one body of code.
    Serve {
        /// Speak MCP on stdin/stdout, for a host that launches us.
        #[arg(long)]
        mcp: bool,
        /// Serve a page on `--addr`: camera, a chat box, and the duck's own skill buttons.
        #[arg(long)]
        web: bool,
        /// Where the panel listens. Every interface by default: the point of the panel is
        /// reaching it from the laptop in your hand, and a duck on a table is not a public
        /// server — pass `127.0.0.1:8770` to keep it to this machine.
        #[arg(long, default_value = "0.0.0.0:8770", value_name = "ADDR")]
        addr: String,
        /// The simulator's outside view, for a page with two plates. Defaults to `[view] host`.
        #[arg(long, value_name = "HOST")]
        view: Option<String>,
        /// Serve MCP over streamable HTTP on this address instead of stdio.
        ///
        /// With `--web` the panel and `/mcp` share one listener, and this address is ignored:
        /// one port for a person with a browser and a model with a URL.
        #[arg(long, value_name = "ADDR")]
        http: Option<String>,
    },

    /// Run the wake word over one recording, and say what it heard.
    ///
    /// This is the desk test: no microphone, no robot, no daemon. Point it at a 16 kHz mono WAV
    /// and it prints the keyword it found, or nothing. A model and a keyword file that fail here
    /// fail everywhere, and this is the only place that can be checked without walking a duck.
    Wake {
        /// The recording to listen to.
        wav: PathBuf,
        /// Directory holding `encoder.onnx`, `decoder.onnx`, `joiner.onnx`, `tokens.txt`.
        #[arg(long, value_name = "DIR")]
        model: Option<PathBuf>,
        /// One keyword per line, in pinyin syllables: `x iǎo y ā @小鸭`.
        #[arg(long, value_name = "FILE")]
        keywords: Option<PathBuf>,
        /// How sure the decoder must be. Lower hears the word in ordinary talk.
        #[arg(long)]
        threshold: Option<f32>,
        /// How much an exact match beats a partial one.
        #[arg(long)]
        score: Option<f32>,
        /// Print the counters: how many chunks, accepts and decodes, and how long each took.
        #[arg(long)]
        trace: bool,
    },

    /// Listen for the wake word on the microphone, then answer what follows.
    ///
    /// After a hit the duck records until the person stops talking, transcribes it, runs one turn
    /// and speaks the answer. Nothing else about it is special: this is the same brain, the same
    /// tools and the same mouth as the panel.
    Listen {
        /// Directory holding the keyword spotter's four files. Defaults to `[wake] model`.
        #[arg(long, value_name = "DIR")]
        model: Option<PathBuf>,
        /// One keyword per line, in pinyin syllables. Defaults to `[wake] keywords`.
        #[arg(long, value_name = "FILE")]
        keywords: Option<PathBuf>,
        /// The voice activity model `silero_vad.onnx`. Defaults to `[vad] model`.
        #[arg(long, value_name = "FILE")]
        vad: Option<PathBuf>,
        /// ALSA capture device. Defaults to `[wake] device`.
        #[arg(long, value_name = "DEVICE")]
        device: Option<String>,
        /// Say one sentence and stop, instead of looping. For a person testing on the desk.
        #[arg(long)]
        once: bool,
        /// Replay a 16 kHz recording instead of listening to a microphone. One turn, then stop.
        #[arg(long, value_name = "FILE")]
        recording: Option<PathBuf>,
        /// Take the microphone from the panel at this address (`http://127.0.0.1:8770`) instead of
        /// an ALSA device. Defaults to `[wake] panel`.
        #[arg(long, value_name = "URL")]
        panel: Option<String>,
        /// Print the counters: how many chunks, accepts and decodes, and how long each took.
        #[arg(long)]
        trace: bool,
    },

    /// Let a model drive, one action per turn, against a goal.
    Think {
        /// What to achieve, in words.
        goal: String,
        /// The model endpoint, overruling `[llm] base`.
        #[arg(long, value_name = "URL")]
        base: Option<String>,
        /// The model name, overruling `[llm] model`.
        #[arg(long, value_name = "NAME")]
        model: Option<String>,
    },
}

impl Cli {
    /// Parse, exiting with clap's own code for `--help`/`--version` and a usage error.
    pub fn parse_args() -> Self {
        Self::parse()
    }

    /// Where the daemon is listening.
    pub fn socket_path(&self) -> PathBuf {
        self.socket.clone().unwrap_or_else(|| PathBuf::from(ROBOT))
    }

    /// Where the depth sensor is listening.
    pub fn tof_path(&self) -> PathBuf {
        self.tof
            .clone()
            .unwrap_or_else(|| PathBuf::from(duck_ipc_proto::socket::TOF))
    }

    /// Where the map daemon is listening.
    pub fn map_path(&self) -> PathBuf {
        self.map
            .clone()
            .unwrap_or_else(|| PathBuf::from(duck_ipc_proto::socket::MAP))
    }
}
