//! Autodiscover: database ISP Thunderbird (ISPDB) + tebakan fallback.
//!
//! Alur: coba `https://autoconfig.thunderbird.net/v1.1/<domain>` dulu
//! (format XML yang sama dipakai Thunderbird, pola diadopsi per ADR-005);
//! bila gagal/tidak ada entri, pakai tebakan host umum. `socketType: plain`
//! selalu dibuang (fail closed — Surust tidak pernah auth tanpa TLS).

use std::time::Duration;

use quick_xml::{Reader, events::{BytesStart, Event}};
use surust_core::TlsMode;

use super::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerCandidate {
    pub host: String,
    pub port: u16,
    pub tls: TlsMode,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Discovery {
    pub imap: Vec<ServerCandidate>,
    pub smtp: Vec<ServerCandidate>,
}

const ISPDB_TIMEOUT: Duration = Duration::from_secs(10);
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Tebakan deterministik bila ISPDB tidak menjawab. Urutan = yang paling
/// umum dulu (port TLS implisit sebelum STARTTLS).
pub fn guess_candidates(domain: &str) -> Discovery {
    let imap_hosts = [
        format!("imap.{domain}"),
        format!("mail.{domain}"),
        domain.to_string(),
    ];
    let smtp_hosts = [
        format!("smtp.{domain}"),
        format!("mail.{domain}"),
        domain.to_string(),
    ];
    let mut imap = Vec::new();
    for host in imap_hosts {
        imap.push(ServerCandidate {
            host: host.clone(),
            port: 993,
            tls: TlsMode::Implicit,
        });
        imap.push(ServerCandidate {
            host,
            port: 143,
            tls: TlsMode::StartTls,
        });
    }
    let mut smtp = Vec::new();
    for host in smtp_hosts {
        smtp.push(ServerCandidate {
            host: host.clone(),
            port: 465,
            tls: TlsMode::Implicit,
        });
        smtp.push(ServerCandidate {
            host: host.clone(),
            port: 587,
            tls: TlsMode::StartTls,
        });
        smtp.push(ServerCandidate {
            host,
            port: 25,
            tls: TlsMode::StartTls,
        });
    }
    Discovery { imap, smtp }
}

/// Cari kandidat server untuk `email`. Sisi yang tidak ada di ISPDB
/// dilengkapi dari tebakan agar selalu ada yang bisa dicoba.
pub async fn discover(email: &str) -> Result<Discovery, Error> {
    let domain = email
        .split('@')
        .nth(1)
        .unwrap_or("")
        .trim()
        .trim_end_matches('.')
        .to_lowercase();
    if domain.is_empty() || !domain.contains('.') {
        return Err(Error::Config(format!(
            "email tidak valid untuk autodiscover: {email}"
        )));
    }
    let ispdb = fetch_ispdb(&domain).await.unwrap_or_default();
    let guess = guess_candidates(&domain);
    Ok(Discovery {
        imap: if ispdb.imap.is_empty() {
            guess.imap
        } else {
            ispdb.imap
        },
        smtp: if ispdb.smtp.is_empty() {
            guess.smtp
        } else {
            ispdb.smtp
        },
    })
}

async fn fetch_ispdb(domain: &str) -> Option<Discovery> {
    let client = reqwest::Client::builder()
        .timeout(ISPDB_TIMEOUT)
        .build()
        .ok()?;
    let text = client
        .get(format!(
            "https://autoconfig.thunderbird.net/v1.1/{domain}"
        ))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .text()
        .await
        .ok()?;
    parse_ispdb(&text)
}

fn server_type(e: &BytesStart<'_>) -> String {
    e.attributes()
        .filter_map(Result::ok)
        .find(|a| a.key.0 == "type")
        .map(|a| {
            let value: &str = &a.value;
            value.to_string()
        })
        .unwrap_or_default()
}

/// Parse XML ISPDB Thunderbird. Murni (tanpa I/O) agar bisa diuji hermetis.
/// Mengembalikan `None` bila tidak ada satu pun server usable.
pub fn parse_ispdb(xml: &str) -> Option<Discovery> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Field {
        Host,
        Port,
        Socket,
    }

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();

    // 0 = incoming, 1 = outgoing. Server lain (mis. POP3) dibuang.
    let mut side: Option<u8> = None;
    let mut proto = String::new();
    let mut host = String::new();
    let mut port = String::new();
    let mut socket = String::new();
    let mut field: Option<Field> = None;
    // (side, proto, host, port, socket)
    let mut raws: Vec<(u8, String, String, String, String)> = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag: &str = e.name().0;
                match tag {
                    "incomingServer" => {
                        side = Some(0);
                        proto = server_type(e);
                        host.clear();
                        port.clear();
                        socket.clear();
                    }
                    "outgoingServer" => {
                        side = Some(1);
                        proto = server_type(e);
                        host.clear();
                        port.clear();
                        socket.clear();
                    }
                    "hostname" => field = Some(Field::Host),
                    "port" => field = Some(Field::Port),
                    "socketType" => field = Some(Field::Socket),
                    _ => field = None,
                }
            }
            Ok(Event::Text(ref e)) => {
                if side.is_none() {
                    continue;
                }
                let text: &str = e;
                match field {
                    Some(Field::Host) => host = text.to_string(),
                    Some(Field::Port) => port = text.to_string(),
                    Some(Field::Socket) => socket = text.to_string(),
                    None => {}
                }
            }
            Ok(Event::End(ref e)) => {
                let tag: &str = e.name().0;
                if tag == "incomingServer" || tag == "outgoingServer" {
                    if let Some(s) = side.take() {
                        raws.push((s, proto.clone(), host.clone(), port.clone(), socket.clone()));
                    }
                    field = None;
                } else if tag == "hostname" || tag == "port" || tag == "socketType" {
                    field = None;
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
        buf.clear();
    }

    let mut out = Discovery::default();
    for (side, proto, host, port, socket) in raws {
        if host.trim().is_empty() {
            continue;
        }
        let port: u16 = match port.parse() {
            Ok(p) => p,
            Err(_) => continue,
        };
        let tls = match socket.as_str() {
            "SSL" => TlsMode::Implicit,
            "STARTTLS" => TlsMode::StartTls,
            _ => continue, // "plain" dan tak dikenal: fail closed.
        };
        let cand = ServerCandidate { host, port, tls };
        match (side, proto.as_str()) {
            (0, "imap") => out.imap.push(cand),
            (1, "smtp") => out.smtp.push(cand),
            _ => {}
        }
    }
    if out.imap.is_empty() && out.smtp.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// TCP connect saja (untuk `autoselect` tanpa password).
pub async fn probe_tcp(host: &str, port: u16) -> bool {
    let op = tokio::net::TcpStream::connect((host, port));
    tokio::time::timeout(PROBE_TIMEOUT, op)
        .await
        .is_ok_and(|r| r.is_ok())
}

/// Connect + baca baris sapaan, cocokkan prefix (`* OK` untuk IMAP,
/// `220` untuk SMTP). False = tak terjangkau / bukan server yang benar.
pub async fn probe_greeting(host: &str, port: u16, prefix: &str) -> bool {
    use tokio::io::AsyncBufReadExt;

    let op = async {
        let sock = tokio::net::TcpStream::connect((host, port))
            .await
            .map_err(|_| ())?;
        let mut reader = tokio::io::BufReader::new(sock);
        let mut line = String::new();
        reader.read_line(&mut line).await.map_err(|_| ())?;
        if line.starts_with(prefix) {
            Ok(())
        } else {
            Err(())
        }
    };
    tokio::time::timeout(PROBE_TIMEOUT, op)
        .await
        .is_ok_and(|r| r.is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fakes::{FakeImap, FakeSmtp};

    const GMAIL_XML: &str = r#"<?xml version="1.0"?>
<clientConfig version="1.1">
  <emailProvider id="googlemail.com">
    <domain>gmail.com</domain>
    <incomingServer type="imap">
      <hostname>imap.gmail.com</hostname>
      <port>993</port>
      <socketType>SSL</socketType>
      <authentication>password-cleartext</authentication>
      <username>%EMAILADDRESS%</username>
    </incomingServer>
    <outgoingServer type="smtp">
      <hostname>smtp.gmail.com</hostname>
      <port>587</port>
      <socketType>STARTTLS</socketType>
      <authentication>password-cleartext</authentication>
      <username>%EMAILADDRESS%</username>
    </outgoingServer>
    <outgoingServer type="smtp">
      <hostname>smtp-plain.gmail.com</hostname>
      <port>25</port>
      <socketType>plain</socketType>
      <authentication>password-cleartext</authentication>
      <username>%EMAILADDRESS%</username>
    </outgoingServer>
  </emailProvider>
</clientConfig>"#;

    #[test]
    fn parse_gmail_ispdb() {
        let d = parse_ispdb(GMAIL_XML).expect("XML valid harus terparse");
        assert_eq!(
            d.imap,
            vec![ServerCandidate {
                host: "imap.gmail.com".to_string(),
                port: 993,
                tls: TlsMode::Implicit,
            }]
        );
        // Server socketType plain harus dibuang (fail closed).
        assert_eq!(
            d.smtp,
            vec![ServerCandidate {
                host: "smtp.gmail.com".to_string(),
                port: 587,
                tls: TlsMode::StartTls,
            }]
        );
    }

    #[test]
    fn parse_xml_rusak_none() {
        assert!(parse_ispdb("bukan xml <bro").is_none());
        assert!(parse_ispdb("<clientConfig></clientConfig>").is_none());
    }

    #[test]
    fn tebakan_urutan_benar() {
        let d = guess_candidates("fork.id");
        assert_eq!(d.imap[0].host, "imap.fork.id");
        assert_eq!((d.imap[0].port, d.imap[0].tls), (993, TlsMode::Implicit));
        assert_eq!((d.imap[1].port, d.imap[1].tls), (143, TlsMode::StartTls));
        assert_eq!(d.smtp[0].host, "smtp.fork.id");
        assert_eq!((d.smtp[0].port, d.smtp[0].tls), (465, TlsMode::Implicit));
    }

    #[tokio::test]
    async fn probe_ke_fake() {
        let imap = FakeImap::spawn("a", "b", false).await;
        let smtp = FakeSmtp::spawn("a", "b").await;
        assert!(probe_greeting("127.0.0.1", imap.addr.port(), "* OK").await);
        assert!(probe_greeting("127.0.0.1", smtp.addr.port(), "220").await);
        assert!(!probe_greeting("127.0.0.1", imap.addr.port(), "220").await);
    }

    #[tokio::test]
    async fn probe_port_mati_false() {
        // Ambil port bebas lalu lepaskan: connect pasti refused.
        let port = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind")
            .local_addr()
            .expect("addr")
            .port();
        assert!(!probe_tcp("127.0.0.1", port).await);
    }

    /// Test live (butuh internet): ISPDB Gmail harus ketemu. Dijalankan
    /// manual oleh user (`cargo test -p surust-net -- --ignored`); CI
    /// (yang boleh tanpa internet) melewatinya.
    #[tokio::test]
    #[ignore]
    async fn live_ispdb_gmail() {
        let d = discover("seseorang@gmail.com")
            .await
            .expect("discover gmail");
        assert!(
            d.imap.iter().any(|c| c.host == "imap.gmail.com"),
            "imap.gmail.com harus ketemu: {d:?}"
        );
        assert!(
            d.smtp.iter().any(|c| c.host == "smtp.gmail.com"),
            "smtp.gmail.com harus ketemu: {d:?}"
        );
    }
}
