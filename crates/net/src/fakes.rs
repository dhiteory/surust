//! Server mail fake loopback untuk integration test (`cargo test`).
//!
//! Berbicara secukupnya agar coroutine pimalaya selesai: IMAP (greeting,
//! CAPABILITY, LOGIN, LOGOUT) dan SMTP (greeting, EHLO, AUTH PLAIN, QUIT).
//! Tanpa TLS — endpoint plaintext hanya bisa dibangun via konstruktor
//! `Endpoint::plaintext` yang khusus `cfg(test)`, jadi jalur produksi
//! (CLI) tidak akan pernah auth tanpa TLS.

use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

async fn write_line(writer: &mut tokio::net::tcp::OwnedWriteHalf, s: &str) {
    let _ = writer.write_all(format!("{s}\r\n").as_bytes()).await;
}

fn dequote(s: &str) -> &str {
    s.trim_matches('"')
}

pub(super) struct FakeImap {
    pub(super) addr: SocketAddr,
    login_seen: Arc<AtomicBool>,
}

impl FakeImap {
    pub(super) async fn spawn(user: &str, pass: &str, starttls_cap: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind fake imap");
        let addr = listener.local_addr().expect("addr fake imap");
        let login_seen = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&login_seen);
        let (user, pass) = (user.to_owned(), pass.to_owned());
        tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else {
                    break;
                };
                let seen = Arc::clone(&seen);
                let (user, pass) = (user.clone(), pass.clone());
                tokio::spawn(
                    async move { serve_imap(sock, &user, &pass, starttls_cap, seen).await },
                );
            }
        });
        Self { addr, login_seen }
    }

    pub(super) fn login_seen(&self) -> bool {
        self.login_seen.load(Ordering::SeqCst)
    }
}

async fn serve_imap(
    sock: TcpStream,
    user: &str,
    pass: &str,
    starttls_cap: bool,
    login_seen: Arc<AtomicBool>,
) {
    let (rh, wh) = sock.into_split();
    let mut reader = BufReader::new(rh);
    let mut writer = wh;
    let caps = if starttls_cap {
        "IMAP4rev1 AUTH=PLAIN LOGIN STARTTLS"
    } else {
        "IMAP4rev1 AUTH=PLAIN LOGIN"
    };
    write_line(&mut writer, &format!("* OK [{caps}] fake-surust ready")).await;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        let mut parts = line.trim_end().splitn(3, ' ');
        let tag = parts.next().unwrap_or("a");
        let cmd = parts.next().unwrap_or("").to_ascii_uppercase();
        let rest = parts.next().unwrap_or("");
        match cmd.as_str() {
            "CAPABILITY" => {
                write_line(&mut writer, &format!("* CAPABILITY {caps}")).await;
                write_line(&mut writer, &format!("{tag} OK capability selesai")).await;
            }
            "LOGIN" => {
                login_seen.store(true, Ordering::SeqCst);
                let args: Vec<&str> = rest.split_whitespace().collect();
                let ok = args.len() == 2 && dequote(args[0]) == user && dequote(args[1]) == pass;
                if ok {
                    write_line(&mut writer, &format!("{tag} OK login selesai")).await;
                } else {
                    write_line(&mut writer, &format!("{tag} NO login gagal")).await;
                }
            }
            "LOGOUT" => {
                write_line(&mut writer, "* BYE fake-surust logout").await;
                write_line(&mut writer, &format!("{tag} OK logout selesai")).await;
                break;
            }
            _ => {
                write_line(&mut writer, &format!("{tag} BAD perintah tak dikenal")).await;
            }
        }
    }
}

pub(super) struct FakeSmtp {
    pub(super) addr: SocketAddr,
}

impl FakeSmtp {
    pub(super) async fn spawn(user: &str, pass: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind fake smtp");
        let addr = listener.local_addr().expect("addr fake smtp");
        let (user, pass) = (user.to_owned(), pass.to_owned());
        tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else {
                    break;
                };
                let (user, pass) = (user.clone(), pass.clone());
                tokio::spawn(async move { serve_smtp(sock, &user, &pass).await });
            }
        });
        Self { addr }
    }
}

async fn serve_smtp(sock: TcpStream, user: &str, pass: &str) {
    let (rh, wh) = sock.into_split();
    let mut reader = BufReader::new(rh);
    let mut writer = wh;
    write_line(&mut writer, "220 fake-surust ESMTP ready").await;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        let t = line.trim_end().to_string();
        let mut parts = t.splitn(3, ' ');
        let cmd = parts.next().unwrap_or("").to_ascii_uppercase();
        let arg1 = parts.next().unwrap_or("");
        let arg2 = parts.next().unwrap_or("");
        match cmd.as_str() {
            "EHLO" | "HELO" => {
                write_line(&mut writer, "250-fake-surust halo").await;
                write_line(&mut writer, "250-AUTH PLAIN LOGIN").await;
                write_line(&mut writer, "250 STARTTLS").await;
            }
            "AUTH" => {
                let initial = if arg1.eq_ignore_ascii_case("PLAIN") && !arg2.is_empty() {
                    arg2.to_string()
                } else if arg1.eq_ignore_ascii_case("PLAIN") {
                    write_line(&mut writer, "334 ").await;
                    line.clear();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        break;
                    }
                    line.trim_end().to_string()
                } else {
                    write_line(&mut writer, "504 mekanisme tak dikenal").await;
                    continue;
                };
                let ok = STANDARD
                    .decode(initial.trim())
                    .ok()
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .map(|s| {
                        let mut it = s.split('\0');
                        let (_authzid, u, p) =
                            (it.next(), it.next().unwrap_or(""), it.next().unwrap_or(""));
                        u == user && p == pass
                    })
                    .unwrap_or(false);
                if ok {
                    write_line(&mut writer, "235 ok").await;
                } else {
                    write_line(&mut writer, "535 auth gagal").await;
                }
            }
            "QUIT" => {
                write_line(&mut writer, "221 bye").await;
                break;
            }
            _ => {
                write_line(&mut writer, "502 perintah tak dikenal").await;
            }
        }
    }
}
