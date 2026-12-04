# Surust — email desktop Linux (Rust)

Scope v1 meniru K-9 Mail: account list, sync all accounts, add account,
settings, export/import settings. Lihat `project-notes/` di workspace
perencanaan untuk roadmap lengkap (repo ini hanya berisi kode).

## Status

STAGE_01: scaffold workspace + CI. Lihat brief tahap di repo perencanaan.

## Prasyarat

- Rust stabil terbaru (`rustup`), git, C compiler.
- Ubuntu / Pop!_OS: `sudo apt install -y build-essential curl git`
- Fedora: `sudo dnf install -y gcc curl git`

## Mulai

```sh
git clone https://github.com/dhiteory/surust.git
cd surust
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
./target/debug/mailctl --version
./target/debug/mailctl account list
./target/debug/mailctl settings show
```

## Layout

```
crates/
  core/      tipe fondasi (app id, path XDG, model + validasi akun)
  storage/   skema SQLite (wiring rusqlite: STAGE_02)
  net/       trait jaringan (implementasi pimalaya: STAGE_02, ADR-006)
  sync/      orkestrasi sync (penuh: STAGE_04)
  settings/  settings global berversion + validasi (penuh: STAGE_05)
  ui/        stub — shell Tauri final: STAGE_07
  cli/       `mailctl` (tool debug/test tahap 02–06)
```

## Lisensi

MPL-2.0. Lihat file `LICENSE`.
