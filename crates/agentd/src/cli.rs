use clap::{Parser, Subcommand, ValueEnum};
use duck_ipc_proto::socket::ROBOT;
use std::path::PathBuf;
#[derive(Debug, Parser)]
#[command(
    name = "agentd",
    version,
    about = "Tools, skills and one binary for a MicroDuck",
    long_about = None,
    override_usage = "agentd <observe|where|step|goto|walk|act|stop|serve|think|wake|listen> [OPTIONS]"
)]
pub struct Cli {
    #[arg(long, global = true, value_name = "PATH")]
    pub socket: Option<PathBuf>,
    #[arg(long, global = true, value_name = "PATH")]
    pub tof: Option<PathBuf>,
    #[arg(long, global = true, value_name = "PATH")]
    pub map: Option<PathBuf>,
    #[arg(long, global = true, value_name = "FILE")]
    pub config: Option<PathBuf>,
    #[arg(long, global = true, value_name = "FILTER")]
    pub log: Option<String>,
    #[arg(long, global = true, value_name = "PATH")]
    pub log_file: Option<PathBuf>,
    #[arg(long, global = true, value_enum, default_value_t = LogFormat::Text, value_name = "FORMAT")]
    pub log_format: LogFormat,
    #[arg(long, global = true, default_value = "all", value_name = "SPEC")]
    pub tools: String,
    #[arg(long, global = true)]
    pub brief_tools: bool,
    #[command(subcommand)]
    pub command: Command,
}
#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub enum LogFormat {
    #[default]
    Text,
    Json,
}
#[derive(Debug, Subcommand)]
pub enum Command {
    Observe {
        #[arg(long)]
        json: bool,
    },
    Where {
        #[arg(long)]
        frame: Option<String>,
    },
    Step {
        #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
        forward: f64,
        #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
        left: f64,
        #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
        turn: f64,
        #[arg(long, default_value_t = 20.0)]
        timeout: f64,
    },
    Goto {
        #[arg(allow_negative_numbers = true)]
        x: f64,
        #[arg(allow_negative_numbers = true)]
        y: f64,
        #[arg(long, value_name = "RAD", allow_negative_numbers = true)]
        yaw: Option<f64>,
        #[arg(long, default_value_t = 20.0, value_name = "SECS")]
        timeout: f64,
    },
    Walk {
        #[arg(long, default_value_t = 0.0)]
        vx: f64,
        #[arg(long, default_value_t = 0.0)]
        vy: f64,
        #[arg(long, default_value_t = 0.0)]
        vyaw: f64,
        #[arg(long, default_value_t = 4.0, value_name = "SECS")]
        seconds: f64,
    },
    Act {
        skill: String,
    },
    Stop,
    Serve {
        #[arg(long)]
        mcp: bool,
        #[arg(long)]
        web: bool,
        #[arg(long, default_value = "0.0.0.0:8770", value_name = "ADDR")]
        addr: String,
        #[arg(long, value_name = "HOST")]
        view: Option<String>,
        #[arg(long, value_name = "ADDR")]
        http: Option<String>,
    },
    Wake {
        wav: PathBuf,
        #[arg(long, value_name = "DIR")]
        model: Option<PathBuf>,
        #[arg(long, value_name = "FILE")]
        keywords: Option<PathBuf>,
        #[arg(long)]
        threshold: Option<f32>,
        #[arg(long)]
        score: Option<f32>,
        #[arg(long)]
        trace: bool,
    },
    Listen {
        #[arg(long, value_name = "DIR")]
        model: Option<PathBuf>,
        #[arg(long, value_name = "FILE")]
        keywords: Option<PathBuf>,
        #[arg(long, value_name = "FILE")]
        vad: Option<PathBuf>,
        #[arg(long, value_name = "DEVICE")]
        device: Option<String>,
        #[arg(long)]
        once: bool,
        #[arg(long, value_name = "FILE")]
        recording: Option<PathBuf>,
        #[arg(long, value_name = "URL")]
        panel: Option<String>,
        #[arg(long)]
        trace: bool,
    },
    Think {
        goal: String,
        #[arg(long, value_name = "URL")]
        base: Option<String>,
        #[arg(long, value_name = "NAME")]
        model: Option<String>,
    },
}
impl Cli {
    pub fn parse_args() -> Self {
        Self::parse()
    }
    pub fn socket_path(&self) -> PathBuf {
        self.socket.clone().unwrap_or_else(|| PathBuf::from(ROBOT))
    }
    pub fn tof_path(&self) -> PathBuf {
        self.tof.clone().unwrap_or_else(|| PathBuf::from(duck_ipc_proto::socket::TOF))
    }
    pub fn map_path(&self) -> PathBuf {
        self.map.clone().unwrap_or_else(|| PathBuf::from(duck_ipc_proto::socket::MAP))
    }
}
