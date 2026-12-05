//! `mailctl`: CLI sementara untuk debug/test tahap 02–06.
//!
//! Password TIDAK PERNAH lewat argumen (agar tidak masuk shell history):
//! `account add` selalu membaca password dari stdin.

use std::io::Read as _;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use surust_core::{Account, ImapConfig, SmtpConfig, TlsMode};
use surust_net::{ConnectionTester, RealTester};
use surust_storage::SecretStore;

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
    /// Tambah akun (password dibaca dari stdin). Tanpa `--auto`, host
    /// manual dipakai; dengan `--auto`, host dicari otomatis lalu diuji.
    /// Koneksi diuji dulu kecuali `--no-test`; hanya yang lolos disimpan.
    Add {
        #[arg(long)]
        email: String,
        #[arg(long)]
        display_name: Option<String>,
        #[arg(long)]
        imap_host: Option<String>,
        #[arg(long, default_value_t = 993)]
        imap_port: u16,
        #[arg(long, value_enum, default_value = "implicit")]
        imap_tls: TlsArg,
        #[arg(long)]
        smtp_host: Option<String>,
        #[arg(long, default_value_t = 465)]
        smtp_port: u16,
        #[arg(long, value_enum, default_value = "implicit")]
        smtp_tls: TlsArg,
        /// Cari host otomatis (ISPDB + tebakan) lalu uji sebelum simpan.
        #[arg(long, default_value_t = false)]
        auto: bool,
        /// Lewati uji koneksi (tidak disarankan; untuk debug saja).
        #[arg(long, default_value_t = false)]
        no_test: bool,
    },
    /// Cari kandidat server otomatis (tanpa password; hanya probe TCP).
    Autoselect { email: String },
    /// Uji koneksi IMAP+SMTP akun tersimpan (pakai secret di keyring).
    Test { id: String },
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

/// Uji pasangan IMAP+SMTP. Error dibungkus dengan label protokol yang jelas.
async fn test_pair(
    email: &str,
    imap: &ImapConfig,
    smtp: &SmtpConfig,
    password: &str,
) -> Result<()> {
    let tester = RealTester::new(email);
    tester
        .test_imap(imap, password)
        .await
        .map_err(|e| anyhow::anyhow!("IMAP {}:{}: {e}", imap.host, imap.port))?;
    tester
        .test_smtp(smtp, password)
        .await
        .map_err(|e| anyhow::anyhow!("SMTP {}:{}: {e}", smtp.host, smtp.port))?;
    Ok(())
}

/// Coba tiap kandidat IMAP lalu tiap kandidat SMTP; kembalikan pasangan
/// pertama yang keduanya lolos auth.
async fn pick_first_working(
    discovery: &surust_net::autodiscover::Discovery,
    email: &str,
    password: &str,
) -> Result<(ImapConfig, SmtpConfig)> {
    let mut imap_ok = None;
    for cand in &discovery.imap {
        let cfg = ImapConfig {
            host: cand.host.clone(),
            port: cand.port,
            tls: cand.tls,
        };
        match RealTester::new(email).test_imap(&cfg, password).await {
            Ok(()) => {
                imap_ok = Some(cfg);
                break;
            }
            Err(e) => eprintln!("lewati imap {}:{} ({e})", cand.host, cand.port),
        }
    }
    let mut smtp_ok = None;
    for cand in &discovery.smtp {
        let cfg = SmtpConfig {
            host: cand.host.clone(),
            port: cand.port,
            tls: cand.tls,
        };
        match RealTester::new(email).test_smtp(&cfg, password).await {
            Ok(()) => {
                smtp_ok = Some(cfg);
                break;
            }
            Err(e) => eprintln!("lewati smtp {}:{} ({e})", cand.host, cand.port),
        }
    }
    match (imap_ok, smtp_ok) {
        (Some(imap), Some(smtp)) => Ok((imap, smtp)),
        _ => bail!("tidak ada pasangan IMAP+SMTP yang lolos untuk {email}"),
    }
}

fn save_account(account: Account, password: &str) -> Result<String> {
    let id = account.id.clone();
    account.validate()?;
    let secrets = surust_storage::OsKeyring::new();
    secrets.put(&id, password)?;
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
    Ok(id)
}

/// Opsi `account add` (struct agar tidak kena lint `too_many_arguments`).
struct AddOptions {
    email: String,
    display_name: Option<String>,
    imap_host: Option<String>,
    imap_port: u16,
    imap_tls: TlsArg,
    smtp_host: Option<String>,
    smtp_port: u16,
    smtp_tls: TlsArg,
    auto: bool,
    no_test: bool,
}

async fn run_add(opts: AddOptions) -> Result<()> {
    let AddOptions {
        email,
        display_name,
        imap_host,
        imap_port,
        imap_tls,
        smtp_host,
        smtp_port,
        smtp_tls,
        auto,
        no_test,
    } = opts;
    let password = read_password_stdin()?;
    if password.is_empty() {
        bail!("password kosong (isi via stdin)");
    }
    let (imap, smtp) = if auto {
        let discovery = surust_net::autodiscover::discover(&email).await?;
        pick_first_working(&discovery, &email, &password).await?
    } else {
        let imap_host = imap_host.context("--imap-host wajib bila tanpa --auto")?;
        let smtp_host = smtp_host.context("--smtp-host wajib bila tanpa --auto")?;
        let imap = ImapConfig {
            host: imap_host,
            port: imap_port,
            tls: imap_tls.into(),
        };
        let smtp = SmtpConfig {
            host: smtp_host,
            port: smtp_port,
            tls: smtp_tls.into(),
        };
        if !no_test {
            test_pair(&email, &imap, &smtp, &password).await?;
        }
        (imap, smtp)
    };
    let account = Account::new(surust_storage::new_id(), email, display_name, imap, smtp);
    let id = save_account(account, &password)?;
    println!("{id}");
    Ok(())
}

async fn run_autoselect(email: String) -> Result<()> {
    use surust_net::autodiscover::{discover, probe_greeting};

    let discovery = discover(&email).await?;
    println!("kandidat IMAP untuk {email}:");
    for cand in &discovery.imap {
        let ok = probe_greeting(&cand.host, cand.port, "* OK").await;
        println!(
            "  {}:{} {:?} terjangkau={}",
            cand.host, cand.port, cand.tls, ok
        );
    }
    println!("kandidat SMTP untuk {email}:");
    for cand in &discovery.smtp {
        let ok = probe_greeting(&cand.host, cand.port, "220").await;
        println!(
            "  {}:{} {:?} terjangkau={}",
            cand.host, cand.port, cand.tls, ok
        );
    }
    Ok(())
}

async fn run_test(id: String) -> Result<()> {
    let conn = surust_storage::open_file(&db_path())?;
    let repo = surust_storage::AccountRepo::new(&conn);
    let stored = repo
        .get(&id)?
        .with_context(|| format!("akun {id} tidak ada"))?;
    let secrets = surust_storage::OsKeyring::new();
    let password = secrets
        .get(&id)?
        .with_context(|| format!("password akun {id} tidak ada di keyring — tambah ulang akun"))?;
    let account = &stored.account;
    let tester = RealTester::for_account(account);
    let imap_result = tester.test_imap(&account.imap, &password).await;
    let smtp_result = tester.test_smtp(&account.smtp, &password).await;
    match &imap_result {
        Ok(()) => println!("IMAP {}:{}: OK", account.imap.host, account.imap.port),
        Err(e) => println!(
            "IMAP {}:{}: GAGAL ({e})",
            account.imap.host, account.imap.port
        ),
    }
    match &smtp_result {
        Ok(()) => println!("SMTP {}:{}: OK", account.smtp.host, account.smtp.port),
        Err(e) => println!(
            "SMTP {}:{}: GAGAL ({e})",
            account.smtp.host, account.smtp.port
        ),
    }
    imap_result.map_err(|e| anyhow::anyhow!("IMAP gagal: {e}"))?;
    smtp_result.map_err(|e| anyhow::anyhow!("SMTP gagal: {e}"))?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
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
                auto,
                no_test,
            } => {
                run_add(AddOptions {
                    email,
                    display_name,
                    imap_host,
                    imap_port,
                    imap_tls,
                    smtp_host,
                    smtp_port,
                    smtp_tls,
                    auto,
                    no_test,
                })
                .await?;
            }
            AccountAction::Autoselect { email } => run_autoselect(email).await?,
            AccountAction::Test { id } => run_test(id).await?,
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
    fn parse_account_add_manual_defaults() {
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
                action: AccountAction::Add { auto: false, .. }
            }
        ));
    }

    #[test]
    fn parse_account_add_auto() {
        let cli = Cli::try_parse_from([
            "mailctl",
            "account",
            "add",
            "--auto",
            "--email",
            "budi@fork.id",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Commands::Account {
                action: AccountAction::Add { auto: true, .. }
            }
        ));
    }

    #[test]
    fn parse_autoselect_and_test() {
        let cli =
            Cli::try_parse_from(["mailctl", "account", "autoselect", "budi@fork.id"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Account {
                action: AccountAction::Autoselect { .. }
            }
        ));
        let cli = Cli::try_parse_from(["mailctl", "account", "test", "id-1"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Account {
                action: AccountAction::Test { .. }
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
