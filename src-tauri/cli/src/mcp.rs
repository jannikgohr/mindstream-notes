//! `mindstream mcp`: the tools of [`mindstream_host::api::mcp`] on standard
//! input and output, for an agent's program that starts its tools itself.

use mindstream_host::api::client::Client;
use mindstream_host::api::mcp::Server;
use mindstream_host::api::DEFAULT_PORT;
use mindstream_host::error::{AppError, AppResult};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::args::Mcp;

pub async fn run(options: Mcp) -> AppResult<()> {
    let token = match (&options.token_file, std::env::var("MINDSTREAM_TOKEN")) {
        (Some(path), _) => std::fs::read_to_string(path)
            .map_err(|err| AppError::InvalidArg(format!("{}: {err}", path.display())))?,
        (None, Ok(token)) => token,
        (None, Err(_)) => String::new(),
    };
    let token = token.trim().to_string();
    if token.is_empty() {
        return Err(AppError::InvalidArg(
            "pass a token in MINDSTREAM_TOKEN or a file with --token-file; \
             `mindstream token create` makes one"
                .into(),
        ));
    }
    let server = Server::new(Client::new(options.port.unwrap_or(DEFAULT_PORT), token)?);
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(answer) = server.answer(&line).await {
            out.write_all(format!("{answer}\n").as_bytes()).await?;
            out.flush().await?;
        }
    }
    Ok(())
}
