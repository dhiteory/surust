//! `mailctl`: CLI sementara untuk debug/test tahap 02–06.
//! UI final (Tauri) hadir di STAGE_07.

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "mailctl",
    version,
    about = "Surust control CLI (sementara; UI final di STAGE_07)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Tampilkan direktori data/config XDG.
    Paths,
    /// Kelola akun (penuh: STAGE_02).
    Account {
        #[command(subcommand)]
        action: AccountAction,
    },
    /// Lihat settings (penuh: STAGE_05).
    Settings {
        #[command(subcommand)]
        action: SettingsAction,
    },
}

#[derive(Debug, Subcommand)]
enum AccountAction {
    /// Daftar akun (STAGE_02: baca dari SQLite).
    List,
}

#[derive(Debug, Subcommand)]
enum SettingsAction {
    /// Tampilkan settings default sebagai JSON.
    Show,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt().init();
    let cli = Cli::parse();
    match cli.command {
        Commands::Paths => {
            let p = surust_core::AppPaths::discover();
            println!("data: {}", p.data_dir.display());
            println!("config: {}", p.config_dir.display());
        }
        Commands::Account {
            action: AccountAction::List,
        } => {
            println!("belum ada akun (diimplementasikan di STAGE_02)");
        }
        Commands::Settings {
            action: SettingsAction::Show,
        } => {
            let s = surust_settings::GlobalSettings::default();
            println!("{}", s.to_json()?);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_account_list() {
        let cli = Cli::try_parse_from(["mailctl", "account", "list"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Account {
                action: AccountAction::List
            }
        ));
    }

    #[test]
    fn parse_settings_show() {
        let cli = Cli::try_parse_from(["mailctl", "settings", "show"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Settings {
                action: SettingsAction::Show
            }
        ));
    }
}
