//! `mindstream mcp`: the tools of [`mindstream_host::api::mcp`] on standard
//! input and output, for an agent's program that starts its tools itself.

use mindstream_host::api::mcp::Server;
use mindstream_host::error::{AppError, AppResult};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::args::Mcp;
use crate::notes::client;

pub async fn run(options: Mcp) -> AppResult<()> {
    let client = client(options.token_file.as_deref(), options.port)?.ok_or_else(|| {
        AppError::InvalidArg(
            "pass a token in MINDSTREAM_TOKEN or a file with --token-file; \
             `mindstream token create` makes one"
                .into(),
        )
    })?;
    let server = Server(client);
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
