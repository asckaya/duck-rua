//! Install, restart and read the log of the duck's `agentd` service.
//!
//! The unit is a *user* unit (`systemctl --user`), because the parts of the duck the panel uses
//! belong to the account: the speaker is group `audio`, and the settings live in
//! `~/.config/agentd/`. Linger is what keeps it running after the ssh session closes, and
//! enabling it is the one step that may need a password — if polkit refuses, this says so
//! instead of pretending to have done it.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result};

/// Two units: `panel` is the page's server and is what runs today; `listen` is the ears. They are
/// separate processes because they fail differently.
#[derive(Clone, Copy, PartialEq, clap::ValueEnum)]
pub enum Which {
    Panel,
    Listen,
}

impl Which {
    fn unit(self) -> &'static str {
        match self {
            Self::Panel => "agentd",
            Self::Listen => "agentd-listen",
        }
    }

    fn process(self) -> &'static str {
        match self {
            Self::Panel => "bin/agentd serve",
            Self::Listen => "bin/agentd listen",
        }
    }

    fn log(self) -> &'static str {
        match self {
            Self::Panel => "~/agentd/panel.log",
            Self::Listen => "~/agentd/listen.log",
        }
    }
}

#[derive(clap::Args)]
pub struct Service {
    /// The duck, as `ssh` knows it.
    #[arg(long, default_value = "duck")]
    duck: String,
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Copy the unit, enable it, start it, and turn linger on.
    Install {
        /// `panel` (the page's server) or `listen` (the ears).
        #[arg(default_value = "panel")]
        which: Which,
    },
    Restart {
        #[arg(default_value = "panel")]
        which: Which,
    },
    Status {
        #[arg(default_value = "panel")]
        which: Which,
    },
    /// Follow the file the unit writes, last 40 lines first.
    Logs {
        #[arg(default_value = "panel")]
        which: Which,
    },
    Stop {
        #[arg(default_value = "panel")]
        which: Which,
    },
    /// Remove the unit; `~/agentd` and `~/.config/agentd` stay.
    Uninstall {
        #[arg(default_value = "panel")]
        which: Which,
    },
}

pub fn run(root: &Path, options: Service) -> Result<()> {
    let duck = options.duck;
    match options.action {
        Action::Install { which } => install(root, &duck, which),
        Action::Restart { which } => {
            remote(
                &duck,
                &format!(
                    "systemctl --user restart {}.service && sleep 1 && systemctl --user --no-pager --lines=0 status {}.service | head -6",
                    which.unit(),
                    which.unit()
                ),
            )?;
            Ok(())
        }
        Action::Status { which } => {
            remote(
                &duck,
                &format!(
                    "systemctl --user --no-pager --lines=8 status {}.service",
                    which.unit()
                ),
            )?;
            Ok(())
        }
        // The units append to a file because this board's journal is not persistent:
        // `journalctl --user` on a fresh boot answers "No journal files were found", which is
        // not a useful log.
        Action::Logs { which } => {
            say(format!("== following {}; ^C to stop", which.log()));
            let script = format!(
                "test -f {} && tail -n 40 -f {} || echo 'no {} yet (has the unit started?)'",
                which.log(),
                which.log(),
                which.log()
            );
            ssh(&duck, &script, true)?;
            Ok(())
        }
        Action::Stop { which } => {
            remote(
                &duck,
                &format!(
                    "systemctl --user stop {}.service && systemctl --user --no-pager --lines=0 status {}.service | head -4",
                    which.unit(),
                    which.unit()
                ),
            )?;
            Ok(())
        }
        Action::Uninstall { which } => {
            remote(
                &duck,
                &format!(
                    "systemctl --user disable --now {}.service 2>/dev/null || true\n\
                 rm -f ~/.config/systemd/user/{}.service\n\
                 systemctl --user daemon-reload\n\
                 echo 'unit removed; ~/agentd and ~/.config/agentd are untouched'",
                    which.unit(),
                    which.unit()
                ),
            )?;
            Ok(())
        }
    }
}

fn install(root: &Path, duck: &str, which: Which) -> Result<()> {
    let unit = root
        .join("deploy")
        .join(format!("{}.service", which.unit()));
    anyhow::ensure!(unit.is_file(), "no unit at {}", unit.display());

    say("== stopping anything started by hand");
    // A process outside the unit would keep the port and the speaker, and the unit would restart
    // forever against "address already in use".
    remote(
        duck,
        &format!(
            "pkill -f \"{}\" 2>/dev/null || true\nsleep 1\npgrep -af \"{}\" || echo \"nothing running by hand\"",
            which.process(),
            which.process()
        ),
    )?;

    say("== copying the unit");
    remote(duck, "mkdir -p ~/.config/systemd/user")?;
    let status = Command::new("scp")
        .arg("-q")
        .arg(&unit)
        .arg(format!(
            "{duck}:.config/systemd/user/{}.service",
            which.unit()
        ))
        .status()
        .context("scp is not on the path")?;
    anyhow::ensure!(status.success(), "copying {} failed", unit.display());

    say("== enabling");
    remote(
        duck,
        &format!(
            "systemctl --user daemon-reload\n\
         systemctl --user enable --now {}.service\n\
         systemctl --user --no-pager --lines=0 status {}.service | head -6",
            which.unit(),
            which.unit()
        ),
    )?;

    say("== linger (runs after the ssh session ends, and at boot)");
    if remote(
        duck,
        "loginctl show-user \"$(id -un)\" | grep -q \"Linger=yes\"",
    )? {
        say("already on");
    } else if remote(duck, "loginctl enable-linger \"$(id -un)\" 2>/dev/null")? {
        say("on");
    } else {
        say("NOT on — run this once as root:");
        say("  sudo loginctl enable-linger microduck");
        say("until then the service starts when someone logs in and stops when the last");
        say("session ends (logind reaps the user manager).");
    }

    match which {
        Which::Panel => {
            say("== panel");
            remote(
                duck,
                "hostname -I 2>/dev/null | cut -d\" \" -f1 | sed \"s|^|  http://|; s|$|:8770|\"",
            )?;
        }
        Which::Listen => {
            say("== ears; the log is where a heard word lands");
            remote(
                duck,
                "tail -n 5 ~/agentd/listen.log 2>/dev/null || echo \"  (nothing logged yet)\"",
            )?;
        }
    }
    Ok(())
}

/// Everything runs as the duck's own login account, whatever it is called: the script goes in on
/// stdin, so quoting stops being a problem the moment it starts being one. The answer is whether
/// the duck said yes — a question like "is linger already on?" is asked this way.
fn remote(duck: &str, script: &str) -> Result<bool> {
    ssh(duck, script, false)
}

fn ssh(duck: &str, script: &str, terminal: bool) -> Result<bool> {
    let mut command = Command::new("ssh");
    command.args(["-o", "ConnectTimeout=8"]);
    if terminal {
        command.arg("-t");
    }
    let mut child = command
        .arg(duck)
        .arg("sh -s")
        .stdin(Stdio::piped())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .context("ssh is not on the path")?;
    child
        .stdin
        .as_mut()
        .context("no stdin for ssh")?
        .write_all(script.as_bytes())?;
    Ok(child.wait()?.success())
}

fn say(message: impl std::fmt::Display) {
    println!("{message}");
}
