//! Starting the pieces of a simulated duck, and being honest about whether they are alive.
//!
//! A daemon here is a process, a log file and a pid file. Nothing keeps a handle: `cargo xtask sim
//! up` exits and the stack keeps running, which is the point of it.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result};

/// A process to start: what to run, where, and the two files that make it findable afterwards.
pub struct Daemon<'a> {
    pub program: &'a Path,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<&'a Path>,
    pub log: std::path::PathBuf,
    pub pid: std::path::PathBuf,
}

impl Daemon<'_> {
    pub fn start(&self) -> Result<u32> {
        let log =
            File::create(&self.log).with_context(|| format!("creating {}", self.log.display()))?;
        let mut command = Command::new(self.program);
        command
            .args(&self.args)
            .envs(self.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        if let Some(cwd) = self.cwd {
            command.current_dir(cwd);
        }
        let child = command
            .spawn()
            .with_context(|| format!("starting {}", self.program.display()))?;
        let pid = child.id();
        fs::write(&self.pid, format!("{pid}\n"))
            .with_context(|| format!("writing {}", self.pid.display()))?;
        Ok(pid)
    }
}

/// A port is listening when something accepts a connection.
pub fn listening(port: u16) -> bool {
    let Ok(mut addresses) = ("127.0.0.1", port).to_socket_addrs() else {
        return false;
    };
    addresses
        .any(|address| TcpStream::connect_timeout(&address, Duration::from_millis(300)).is_ok())
}

pub fn wait_for_port(port: u16) -> bool {
    for _ in 0..150 {
        if listening(port) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

pub fn is_socket(path: &Path) -> bool {
    fs::metadata(path)
        .map(|meta| meta.file_type().is_socket())
        .unwrap_or(false)
}

pub fn wait_for_socket(path: &Path) -> bool {
    for _ in 0..100 {
        if is_socket(path) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// One JSON-RPC line to a unix socket, one answer back. `robotd` speaks this and nothing else.
pub fn rpc(socket: &Path, method: &str, params: Option<&str>) -> Result<String> {
    let mut stream = UnixStream::connect(socket)
        .with_context(|| format!("connecting to {}", socket.display()))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut request = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": method});
    if let Some(params) = params {
        request["params"] = serde_json::from_str(params).context("params are not JSON")?;
    }
    stream.write_all(format!("{request}\n").as_bytes())?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    Ok(line.trim_end().to_owned())
}

/// The trunk height the body is reporting, or `None` if the body did not answer this time.
pub fn trunk_height(port: u16) -> Option<f64> {
    let stream = TcpStream::connect_timeout(
        &("127.0.0.1", port).to_socket_addrs().ok()?.next()?,
        Duration::from_secs(2),
    )
    .ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut writer = stream.try_clone().ok()?;
    let mut reader = BufReader::new(stream);

    let mut line = String::new();
    writer
        .write_all(b"{\"op\":\"hello\",\"protocol\":1,\"joints\":15}\n")
        .ok()?;
    reader.read_line(&mut line).ok()?;
    writer.write_all(b"{\"op\":\"read\"}\n").ok()?;
    line.clear();
    reader.read_line(&mut line).ok()?;
    let reply: serde_json::Value = serde_json::from_str(&line).ok()?;
    reply.get("trunk_z").and_then(serde_json::Value::as_f64)
}

/// The names a state directory holds, and none of them start with anything else.
pub const NAMES: [&str; 6] = ["robotd", "body", "mediad", "fidelity", "tofd", "mapd"];

pub fn tail(path: &Path, lines: usize) -> Result<()> {
    let status = Command::new("tail")
        .args(["-n", &lines.to_string()])
        .arg(path)
        .status()
        .with_context(|| format!("reading {}", path.display()))?;
    anyhow::ensure!(status.success(), "no {}", path.display());
    Ok(())
}

/// Stop a pid only if it is still the program the pidfile claims it is: after a crash on a busy
/// machine a reused pid can name something that is not ours.
fn stop(pid: u32, expected: &[&str]) {
    let command = Command::new("ps")
        .args(["-o", "command=", "-p", &pid.to_string()])
        .output()
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).to_string())
        .unwrap_or_default();
    if !expected.iter().any(|needle| command.contains(needle)) {
        return;
    }
    let _ = Command::new("kill").arg(pid.to_string()).status();
    for _ in 0..20 {
        if !alive(pid) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // The MuJoCo body does not always take a SIGTERM while it is inside a physics step, and a
    // leftover body holds its port — which makes the next `up` look like it failed to start.
    if alive(pid) {
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
    }
}

pub fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Stop one daemon by its pidfile, leaving the rest of the stack alone.
pub fn stop_one(state: &Path, name: &str, expected: &[&str]) {
    let pidfile = state.join(format!("{name}.pid"));
    if let Ok(text) = fs::read_to_string(&pidfile) {
        if let Ok(pid) = text.trim().parse::<u32>() {
            stop(pid, expected);
        }
        let _ = fs::remove_file(&pidfile);
    }
}

pub fn stop_all(state: &Path, patterns: &[String], sockets: &[&Path]) {
    let ownership: [&[&str]; 5] = [
        &["robotd"],
        &["body_server"],
        &["mediad"],
        &["fidelity"],
        &["tofd"],
    ];
    for (name, expected) in NAMES.iter().zip(ownership) {
        let pidfile = state.join(format!("{name}.pid"));
        let Ok(text) = fs::read_to_string(&pidfile) else {
            continue;
        };
        if let Ok(pid) = text.trim().parse::<u32>() {
            stop(pid, expected);
        }
        let _ = fs::remove_file(&pidfile);
    }
    // A pidfile only knows about the last `up`, so sweep for the processes themselves. Every
    // pattern carries the port or the path that makes it ours.
    for pattern in patterns {
        let _ = Command::new("pkill")
            .args(["-f", pattern])
            .stderr(Stdio::null())
            .status();
    }
    for socket in sockets {
        let _ = fs::remove_file(socket);
    }
}

pub fn ensure_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path).with_context(|| format!("creating {}", path.display()))
}

/// Append a line to a file, creating it. Used for the generated `robotd.toml`.
pub fn write_file(path: &Path, contents: &str) -> Result<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .with_context(|| format!("writing {}", path.display()))?;
    file.write_all(contents.as_bytes())?;
    Ok(())
}

/// sherpa-onnx is a C library and `agentd` links it: on the duck it sits in `~/agentd/lib`, on a
/// laptop wherever it was unpacked. Neither `dyld` nor `ld.so` guesses, so the caller says where.
pub fn library_path(command: &mut Command, directory: &Option<PathBuf>) {
    let Some(directory) = directory else { return };
    for name in ["DYLD_LIBRARY_PATH", "LD_LIBRARY_PATH"] {
        let current = std::env::var(name).unwrap_or_default();
        let joined = match current.is_empty() {
            true => directory.display().to_string(),
            false => format!("{}:{current}", directory.display()),
        };
        command.env(name, joined);
    }
}
