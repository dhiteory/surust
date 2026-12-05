//! `mailctl`: CLI sementara untuk debug/test tahap 02–06.
//!
//! Password TIDAK PERNAH lewat argumen (agar tidak masuk shell history):
//! `account add` selalu membaca password dari stdin.

use std::io::Read as _;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use surust_core::{Account, TlsMode};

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
    /// Kelola akun (tersimpan di SQLite + OS keyring).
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

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TlsArg {
    Implicit,
    Starttls,
}

impl From<TlsArg> for TlsMode {
    fn from(v: TlsArg) -> Self {
        match v {
            TlsArg::Implicit => TlsMode::Implicit,
            TlsArg::Starttls => TlsMode::StartTls,
        }
    }
}

#[derive(Debug, Subcommand)]
enum AccountAction {
    /// Daftar semua akun.
    List,
    /// Tambah akun (password dibaca dari stdin).
    Add {
        #[arg(long)]
        email: String,
        #[arg(long)]
        display_name: Option<String>,
        #[arg(long)]
        imap_host: String,
        #[arg(long, default_value_t = 993)]
        imap_port: u16,
        #[arg(long, value_enum, default_value = "implicit")]
        imap_tls: TlsArg,
        #[arg(long)]
        smtp_host: String,
        #[arg(long, default_value_t = 465)]
        smtp_port: u16,
        #[arg(long, value_enum, default_value = "implicit")]
        smtp_tls: TlsArg,
    },
    /// Aktifkan akun.
    Enable { id: String },
    /// Nonaktifkan akun.
    Disable { id: String },
    /// Hapus akun (termasuk secret-nya di keyring).
    Remove { id: String },
    /// Jadikan akun default.
    SetDefault { id: String },
}

#[derive(Debug, Subcommand)]
enum SettingsAction {
    /// Tampilkan settings default sebagai JSON.
    Show,
}

fn db_path() -> std::path::PathBuf {
    surust_core::AppPaths::discover().data_dir.join("surust.db")
}

fn with_repo(f: impl FnOnce(&surust_storage::AccountRepo<'_>) -> Result<()>) -> Result<()> {
    let conn = surust_storage::open_file(&db_path())?;
    let repo = surust_storage::AccountRepo::new(&conn);
    f(&repo)
}

fn read_password_stdin() -> Result<String> {
    let mut s = String::new();
    std::io::stdin()
        .read_to_string(&mut s)
        .context("gagal baca password dari stdin")?;
    Ok(s.trim_end_matches(['\n', '\r']).to_string())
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
        Commands::Account { action } => match action {
            AccountAction::List => with_repo(|repo| {
                for s in repo.all()? {
                    let a = &s.account;
                    println!(
                        "{}\t{}\tdefault={} enabled={}",
                        a.id, a.email, a.is_default, a.enabled
                    );
                }
                Ok(())
            })?,
            AccountAction::Add {
                email,
                display_name,
                imap_host,
                imap_port,
                imap_tls,
                smtp_host,
                smtp_port,
                smtp_tls,
            } => {
                let password = read_password_stdin()?;
                if password.is_empty() {
                    anyhow::bail!("password kosong (isi via stdin)");
                }
                let id = surust_storage::new_id();
                let account = Account::new(
                    id.clone(),
                    email,
                    display_name,
                    surust_core::ImapConfig {
                        host: imap_host,
                        port: imap_port,
                        tls: imap_tls.into(),
                    },
                    surust_core::SmtpConfig {
                        host: smtp_host,
                        port: smtp_port,
                        tls: smtp_tls.into(),
                    },
                );
                account.validate()?;
                let secrets = surust_storage::OsKeyring::new();
                secrets.put(&id, &password)?;
                let stored = surust_storage::StoredAccount {
                    account,
                    secret_ref: Some(surust_storage::keyring_ref(&id)),
                };
                if let Err(e) = with_repo(|repo| {
                    repo.insert(&stored)?;
                    Ok(())
                }) {
                    let _ = secrets.delete(&id);
                    return Err(e);
                }
                println!("{id}");
            }
            AccountAction::Enable { id } => with_repo(|repo| {
                repo.set_enabled(&id, true)?;
                println!("diaktifkan {id}");
                Ok(())
            })?,
            AccountAction::Disable { id } => with_repo(|repo| {
                repo.set_enabled(&id, false)?;
                println!("dinonaktifkan {id}");
                Ok(())
            })?,
            AccountAction::Remove { id } => with_repo(|repo| {
                repo.remove(&id)?;
                let secrets = surust_storage::OsKeyring::new();
                if let Err(e) = secrets.delete(&id) {
                    eprintln!("peringatan: secret gagal dihapus: {e}");
                }
                println!("dihapus {id}");
                Ok(())
            })?,
            AccountAction::SetDefault { id } => with_repo(|repo| {
                repo.set_default(&id)?;
                println!("default {id}");
                Ok(())
            })?,
        },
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
    fn parse_account_add_defaults() {
        let cli = Cli::try_parse_from([
            "mailctl",
            "account",
            "add",
            "--email",
            "budi@fork.id",
            "--imap-host",
            "mail.fork.id",
            "--smtp-host",
            "mail.fork.id",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Commands::Account {
                action: AccountAction::Add { .. }
            }
        ));
    }

    #[test]
    fn parse_enable_disable_remove_default() {
        for args in [
            vec!["mailctl", "account", "enable", "id-1"],
            vec!["mailctl", "account", "disable", "id-1"],
            vec!["mailctl", "account", "remove", "id-1"],
            vec!["mailctl", "account", "set-default", "id-1"],
        ] {
            assert!(Cli::try_parse_from(args).is_ok());
        }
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
