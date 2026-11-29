mod build;
mod draw;
mod init;
mod lock;
#[cfg(test)]
mod testing;
mod typst;
mod ui;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Question banks in Typst, sampled into exams with balanced versions.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create a course: a folder with the question bank
    Init {
        /// The course folder, e.g. exams
        dir: PathBuf,
    },
    /// Create a term inside a course: a folder for that term's exams
    Term {
        /// The term folder, e.g. W2027
        dir: PathBuf,
    },
    /// Draw the exam's questions (once) and render its PDFs
    Build {
        /// The exam file, e.g. midterm.typ
        exam: PathBuf,
        /// Throw away the current draw and draw again
        #[arg(long)]
        redraw: bool,
        /// Seed for a new draw; needs --redraw once the exam is drawn (default: random, saved in the lock file)
        #[arg(long)]
        seed: Option<u64>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Init { dir } => init::course(dir),
        Command::Term { dir } => init::term(dir),
        Command::Build { exam, redraw, seed } => build::run(&exam, redraw, seed),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            ui::error(&format!("{e:#}"));
            ExitCode::FAILURE
        }
    }
}
