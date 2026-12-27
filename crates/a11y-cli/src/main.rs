//! `a11y-cli` is a small AT-SPI2 helper invoked by the Memoh workspace
//! Computer Use tools. It probes the accessibility bus, walks the desktop
//! accessibility tree to produce a flat ref list (`e1..eN`), and performs
//! ref-based click/type/fill actions on the focused desktop. When an action
//! cannot be performed through AT-SPI, the binary returns a `fallback`
//! coordinate that the Go caller will replay over RFB.

#[cfg(target_os = "linux")]
use a11y_cli::{action, probe, snapshot};
#[cfg(target_os = "linux")]
use anyhow::Result;
#[cfg(target_os = "linux")]
use clap::{Parser, Subcommand};

/// Top-level CLI definition.
#[cfg(target_os = "linux")]
#[derive(Parser)]
#[command(name = "a11y-cli", about = "Memoh workspace AT-SPI2 helper", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[cfg(target_os = "linux")]
#[derive(Subcommand)]
enum Command {
    /// Connect to the accessibility bus and report status as JSON.
    Probe,
    /// Walk the desktop accessibility tree and emit a flat snapshot.
    Snapshot {
        /// Hard cap on the number of interactive nodes returned.
        #[arg(long, default_value_t = 300)]
        limit: usize,
    },
    /// Invoke the default action (typically "click") on a ref.
    Click {
        #[arg(long)]
        r#ref: String,
        #[arg(long)]
        snapshot_id: uuid::Uuid,
    },
    /// Insert text into the editable element backing a ref.
    Type {
        #[arg(long)]
        r#ref: String,
        #[arg(long)]
        snapshot_id: uuid::Uuid,
        #[arg(long)]
        text: String,
    },
    /// Replace the editable contents of a ref.
    Fill {
        #[arg(long)]
        r#ref: String,
        #[arg(long)]
        snapshot_id: uuid::Uuid,
        #[arg(long)]
        text: String,
    },
}

#[cfg(target_os = "linux")]
fn main() -> Result<()> {
    let cli = Cli::parse();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async move {
            match cli.command {
                Command::Probe => probe::run().await,
                Command::Snapshot { limit } => snapshot::run(limit).await,
                Command::Click { r#ref, snapshot_id } => action::click(snapshot_id, &r#ref).await,
                Command::Type {
                    r#ref,
                    snapshot_id,
                    text,
                } => action::type_text(snapshot_id, &r#ref, &text).await,
                Command::Fill {
                    r#ref,
                    snapshot_id,
                    text,
                } => action::fill_text(snapshot_id, &r#ref, &text).await,
            }
        })
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("a11y-cli requires Linux AT-SPI2.");
    std::process::ExitCode::FAILURE
}
