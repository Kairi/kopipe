use anyhow::Result;
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(name = "kopipe", about = "Fast Rust + GPUI clipboard manager for Wayland / Omarchy")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Launch the GPUI popup window
    Ui,
    /// Run the background clipboard watcher daemon
    Daemon,
    /// Toggle the GPUI popup window via IPC
    Toggle,
    /// Pause clipboard recording (incognito mode)
    Pause,
    /// Resume clipboard recording
    Resume,
    /// Print daemon and history status
    Status,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    let cli = Cli::parse();
    match cli.command {
        Command::Ui => {
            kopipe_ui::run_ui_spike();
        }
        Command::Daemon => {
            println!("kopipe daemon: planned for Milestone 1");
        }
        Command::Toggle => {
            println!("kopipe toggle: planned for Milestone 1");
        }
        Command::Pause => {
            println!("kopipe pause: planned for Milestone 1");
        }
        Command::Resume => {
            println!("kopipe resume: planned for Milestone 1");
        }
        Command::Status => {
            let store = kopipe_store::Store::open_in_memory()?;
            let palette = kopipe_platform_linux::load_omarchy_theme();
            println!(
                "kopipe status: theme={} socket={} history_count={}",
                palette.name,
                kopipe_ipc::default_socket_path().display(),
                store.history_count()?
            );
        }
    }
    Ok(())
}
