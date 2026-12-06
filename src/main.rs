mod cache;
mod config;
mod escape;
mod render;

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::{path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Project directory containing the default config and value files
    #[arg(long, global = true, default_value = ".")]
    root: PathBuf,
    #[arg(long, global = true, default_value = "raplace.toml")]
    config: PathBuf,
    /// Archive and index directory (relative to root unless absolute)
    #[arg(long, global = true, default_value = "build/raplace")]
    cache: PathBuf,
    /// Generated file directory (relative to root unless absolute)
    #[arg(long, global = true, default_value = ".")]
    output: PathBuf,
    /// Additional dotenv overlay, applied last (repeatable)
    #[arg(long, global = true)]
    env: Vec<PathBuf>,
    /// Rayon workers (defaults to available logical CPUs)
    #[arg(long, global = true)]
    jobs: Option<std::num::NonZeroUsize>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Render new or stale files
    Render,
}

fn run(cli: Cli) -> Result<()> {
    if let Some(jobs) = cli.jobs {
        rayon::ThreadPoolBuilder::new()
            .num_threads(jobs.get())
            .build_global()?;
    }
    match cli.command {
        Command::Render => render::run(&cli),
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("raplace: {error:#}");
            ExitCode::FAILURE
        }
    }
}
