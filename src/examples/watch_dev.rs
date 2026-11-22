use std::{
    io,
    process::{Command, ExitCode},
};

#[cfg(unix)]
use std::os::unix::process::CommandExt;

fn main() -> ExitCode {
    let mut watcher = Command::new("watchexec");
    watcher
        .args([
            "--restart",
            "--watch",
            "src/src",
            "--watch",
            "src/Cargo.toml",
            "--watch",
            "src/Cargo.lock",
        ])
        .args(std::env::args_os().skip(1))
        .args(["--", "cargo", "dev"]);

    // Replace the launcher so the watcher receives terminal signals directly.
    #[cfg(unix)]
    let error = watcher.exec();
    #[cfg(not(unix))]
    let error = match watcher.status() {
        Ok(status) if status.success() => return ExitCode::SUCCESS,
        Ok(_) => return ExitCode::FAILURE,
        Err(error) => error,
    };

    if error.kind() == io::ErrorKind::NotFound {
        eprintln!("watchexec is required. On macOS, run: brew install watchexec");
    } else {
        eprintln!("Failed to start watchexec: {error}");
    }
    ExitCode::FAILURE
}
