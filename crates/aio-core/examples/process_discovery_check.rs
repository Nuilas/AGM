//! Yalnız kurulum/süreç keşfi: storage/bootstrap, keyring, token ve stop çağrısı yok.
use aio_core::platform::{
    paths::AppPaths,
    processes::{self, ProcessKind},
};
use anyhow::Result;
use serde_json::json;

fn main() -> Result<()> {
    let paths = AppPaths::discover()?;
    let found = processes::discovered_processes(&paths)?;
    let pids: Vec<_> = found.iter().map(|(pid, _)| *pid).collect();
    let roles: Vec<_> = found
        .iter()
        .map(|(pid, kind)| {
            json!({
                "pid": pid,
                "role": match kind {
                    ProcessKind::App => "ide",
                    ProcessKind::LanguageServer => "language_server",
                },
            })
        })
        .collect();
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "running": !found.is_empty(),
            "pids": pids,
            "processes": roles,
        }))?
    );
    Ok(())
}
