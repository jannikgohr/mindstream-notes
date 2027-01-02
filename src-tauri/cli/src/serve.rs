//! A vault kept open and in sync, for as long as the program runs.

use mindstream_host::error::{AppError, AppResult};
use mindstream_host::sync::{feed, scheduler, Vault};
use mindstream_host::vault::OpenVault;

pub async fn run(vault: OpenVault, name: &str) -> AppResult<()> {
    vault.follow_sync_settings()?;
    match vault.session()?.info()? {
        Some(info) => log::info!(
            "serving the vault {name:?}, signed in as {} on {}",
            info.username,
            info.server_url
        ),
        None => log::warn!("serving the vault {name:?}, which is not signed in to a sync server"),
    }
    let tasks = [
        tokio::spawn(scheduler::keep_syncing(vault.clone())),
        tokio::spawn(feed::keep_hearing(vault.clone())),
    ];
    told_to_stop().await?;
    log::info!("stopping");
    let closed = tokio::task::spawn_blocking(move || vault.close()).await;
    tasks.iter().for_each(|task| task.abort());
    closed.map_err(|e| AppError::InvalidArg(format!("close: {e}")))?
}

async fn told_to_stop() -> AppResult<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminated = signal(SignalKind::terminate())?;
        tokio::select! {
            interrupted = tokio::signal::ctrl_c() => interrupted?,
            _ = terminated.recv() => {}
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await?;
    Ok(())
}
