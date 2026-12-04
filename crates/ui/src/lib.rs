//! Stub shell desktop. Shell Tauri final (account list, sync all, wizard,
//! settings, export/import) dibangun di STAGE_07; tahap 02–06 memakai `mailctl`.

/// Penanda versi stub agar wiring workspace terverifikasi sejak STAGE_01.
pub fn placeholder() -> &'static str {
    "surust-ui: shell Tauri hadir di STAGE_07"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stub_linked() {
        assert!(placeholder().contains("STAGE_07"));
    }
}
