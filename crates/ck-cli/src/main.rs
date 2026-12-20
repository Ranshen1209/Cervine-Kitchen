mod cli;
mod commands;
mod progress;

use ck_common::{CancelToken, CkError};
use clap::Parser;
use cli::{Cli, Command};
use progress::CliProgressSink;
use std::process::ExitCode;

fn exit_code_for_error(err: &CkError) -> u8 {
    match err {
        CkError::InvalidArgument(_) | CkError::InvalidPath(_) => 2,
        CkError::NotFound(_) => 3,
        CkError::Integrity(_) => 4,
        CkError::Unsupported(_) => 5,
        CkError::Canceled => 130,
        CkError::Io(_)
        | CkError::InvalidFormat { .. }
        | CkError::ExternalTool { .. }
        | CkError::Serde(_)
        | CkError::Other(_) => 1,
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let quiet = cli.quiet;
    let is_mcp = matches!(cli.command, Command::Mcp { .. });

    let token = CancelToken::new();
    let ctrl_c_token = token.clone();
    let signal_task = tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            ctrl_c_token.cancel();
            if !is_mcp {
                eprintln!("[warn] Ctrl+C received, canceling operation...");
            }
        }
    });

    let sink = CliProgressSink::new(token, quiet);
    let result = tokio::task::spawn_blocking(move || commands::run(cli, &sink)).await;
    signal_task.abort();

    match result {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(err)) => {
            eprintln!("error: {err}");
            ExitCode::from(exit_code_for_error(&err))
        }
        Err(join_err) => {
            eprintln!("error: internal task failure: {join_err}");
            ExitCode::from(1)
        }
    }
}
