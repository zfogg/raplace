mod cache;
mod command;
mod config;
mod cstruct;
mod encoding;
mod escape;
mod hook;
mod order;
mod render;
mod workers;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use std::{path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(version, about, arg_required_else_help = true)]
struct Cli {
    /// Starting directory for project discovery (defaults to the working directory)
    #[arg(long, global = true, default_value = ".")]
    root: PathBuf,
    /// Read a TOML configuration file (relative to the project root unless absolute)
    #[arg(long, visible_alias = "config", global = true)]
    config_file: Option<PathBuf>,
    /// Read TOML configuration fragments in Raplace's deterministic hash order
    #[arg(long, global = true)]
    config_dir: Option<PathBuf>,
    /// Maximum number of nested config directories below the config root
    #[arg(long, global = true, default_value_t = config::DEFAULT_RECUR_LIMIT)]
    config_dir_recur_limit: usize,
    /// Use only user and system configuration, without discovering a project
    #[arg(long, global = true, conflicts_with_all = ["config_file", "config_dir"])]
    no_project: bool,
    /// Use project configuration and only explicitly selected dotenv layers
    #[arg(long, global = true, conflicts_with = "no_project")]
    project_only: bool,
    /// Verify template and output bytes even if their timestamps match
    #[arg(long, global = true)]
    verify_content: bool,
    /// Rerun cached commands and replace their results
    #[arg(long, global = true)]
    refresh_commands: bool,
    /// Allow replacement of existing files the cache has not recorded
    #[arg(long, global = true)]
    allow_overwrite: bool,
    /// Report stale outputs without writing or removing generated files
    #[arg(long, global = true)]
    check: bool,
    /// Write the list of inputs and outputs to this JSON file
    #[arg(long, global = true)]
    manifest: Option<PathBuf>,
    /// Print a starter config or write it to FILE
    #[arg(long, value_name = "FILE", num_args = 0..=1)]
    create_config: Option<Option<PathBuf>>,
    /// Cache directory (overrides RAPLACE_CACHE_DIR and RAPLACE_CACHE_FILE)
    #[arg(long, alias = "cache", global = true, conflicts_with = "cache_file")]
    cache_dir: Option<PathBuf>,
    /// Exact archive path (overrides RAPLACE_CACHE_DIR and RAPLACE_CACHE_FILE)
    #[arg(long, global = true, conflicts_with = "cache_dir")]
    cache_file: Option<PathBuf>,
    /// Generated file directory (relative to root unless absolute)
    #[arg(long, global = true, default_value = ".")]
    output: PathBuf,
    /// Additional dotenv overlay, applied last (repeatable)
    #[arg(long, global = true)]
    env: Vec<PathBuf>,
    /// Config parsing and rendering workers (overrides RAPLACE_JOBS)
    #[arg(long, global = true)]
    jobs: Option<std::num::NonZeroUsize>,
    /// Encoding of template sources and rendered files
    #[arg(long, global = true, value_enum, default_value_t = encoding::Encoding::Utf8)]
    encoding: encoding::Encoding,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Render new or stale files
    Render,
    /// Print the embedded CMake module or export it to a file
    Cmake {
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Print a Git hook or install hooks in the repository
    Hook {
        #[arg(long)]
        install: bool,
        /// Check generated files against the staged tree at pre-commit
        #[arg(long)]
        check_staged: bool,
    },
}

fn run(cli: Cli) -> Result<()> {
    // Clap checks conflicts within each command, but these are global options.
    if cli.cache_dir.is_some() && cli.cache_file.is_some() {
        bail!("use only one of --cache-dir and --cache-file");
    }
    if let Some(path) = &cli.create_config {
        if cli.command.is_some() {
            bail!("--create-config must be used without a subcommand");
        }
        let path = path.as_ref().map(|path| cli.root.join(path));
        return config::create(
            path.as_deref(),
            &mut std::io::stdin().lock(),
            &mut std::io::stdout().lock(),
            &mut std::io::stderr().lock(),
        );
    }
    match cli.command {
        Some(Command::Render) => {
            workers::initialize(cli.jobs)?;
            render::run(&cli)
        }
        Some(Command::Cmake { file }) => {
            let module = include_str!("../cmake/Raplace.cmake");
            if let Some(file) = file {
                render::publish(&file, module.as_bytes())?;
            } else {
                print!("{module}");
            }
            Ok(())
        }
        Some(Command::Hook {
            install,
            check_staged,
        }) => hook::run(&cli, install, check_staged),
        None => bail!("specify a subcommand or --create-config"),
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
