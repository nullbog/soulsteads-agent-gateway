use clap::{Parser, Subcommand};
use std::{
    env,
    io::{self, Write},
    path::PathBuf,
    process::{Command, Stdio},
};

#[rustfmt::skip]
#[path = "../vendor/soulsteads-platform/user_service.rs"]
#[allow(dead_code)]
mod user_service;

const UNIT: &str = "soulsteads-agent-gateway.service";
const LAUNCH_AGENT: &str = "org.soulsteads.agent-gateway";

#[derive(Parser)]
#[command(
    name = "soulsteads-agent-gateway service",
    about = "Manage the locally installed Gateway user service."
)]
struct Args {
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Args)]
struct Report {
    /// Print machine-readable service status.
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum Action {
    /// Install the user service with the existing private Gateway policy.
    Install {
        /// Start the installed service now.
        #[arg(long)]
        start: bool,
        /// Use a manually entered setup code for new owner enrollment.
        #[arg(long)]
        require_setup_code: bool,
    },
    Start(Report),
    Stop(Report),
    Restart(Report),
    Status(Report),
    Enable(Report),
    Disable(Report),
    /// Remove the definition and keep the private Gateway data.
    Uninstall {
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        json: bool,
    },
}

pub(crate) fn run() -> io::Result<()> {
    let args = Args::parse_from(
        std::iter::once(std::ffi::OsString::from("soulsteads-agent-gateway service"))
            .chain(env::args_os().skip(2)),
    );
    let (action, json) = match args.action {
        Action::Install {
            start,
            require_setup_code,
        } => return install(start, require_setup_code),
        Action::Start(report) => ("start", report.json),
        Action::Stop(report) => ("stop", report.json),
        Action::Restart(report) => ("restart", report.json),
        Action::Status(report) => ("status", report.json),
        Action::Enable(report) => ("enable", report.json),
        Action::Disable(report) => ("disable", report.json),
        Action::Uninstall { yes: true, json } => ("uninstall", json),
        Action::Uninstall { .. } => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Pass --yes to uninstall the Gateway user service.",
            ));
        }
    };
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Set HOME to an absolute path.")
        })?;
    let (definition, executable) = if cfg!(target_os = "macos") {
        (
            home.join("Library/LaunchAgents")
                .join(format!("{LAUNCH_AGENT}.plist")),
            env::current_exe()?,
        )
    } else {
        let config = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        (
            config.join("systemd/user").join(UNIT),
            home.join(".soulsteads/bin/soulsteads-agent-gateway"),
        )
    };
    let output = user_service::control(
        UNIT,
        Some(LAUNCH_AGENT),
        &definition,
        &executable,
        action,
        json,
    )?;
    println!("{}", output.trim_end());
    Ok(())
}

fn install(start: bool, require_setup_code: bool) -> io::Result<()> {
    let executable = env::current_exe()?;
    let (mut command, program): (Command, &[u8]) = match env::consts::OS {
        "linux" => {
            let mut command = Command::new("/bin/bash");
            command.args(["-s", "--"]);
            if !start {
                command.arg("--defer-start");
            }
            if require_setup_code {
                command.arg("--require-setup-code");
            }
            command.args(["--user", "install"]).arg(executable);
            (command, include_bytes!("../scripts/install-service.sh"))
        }
        "macos" => {
            let mut command = Command::new("/usr/bin/python3");
            command.arg("-").arg(executable);
            if start {
                command.arg("--start");
            }
            if require_setup_code {
                command.arg("--require-setup-code");
            }
            (
                command,
                include_bytes!("../scripts/install-launch-agent.py"),
            )
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Gateway user services require Linux or macOS.",
            ));
        }
    };
    let mut child = command.stdin(Stdio::piped()).spawn()?;
    let written = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("Could not start the Gateway installer."))?
        .write_all(program);
    let status = child.wait()?;
    written?;
    if !status.success() {
        return Err(io::Error::other(
            "Gateway user service installation failed.",
        ));
    }
    Ok(())
}
