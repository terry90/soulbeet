//! Library Care Studio, Track Retag/Rematch modal, Batch Delete Guard modal,
//! and Plain-English System Readiness checklist.

mod batch_delete_modal;
mod focus;
mod gap_box;
mod loaded;
#[cfg(test)]
mod page_tests;
mod press_guard;
mod readiness_panel;
mod replace_dialog;
mod retag_modal;
mod server;
mod studio;
mod tools;

pub use batch_delete_modal::BatchDeleteGuardModal;
pub use readiness_panel::SystemReadinessPanel;
pub use retag_modal::{TrackRetagDialog, TrackRetagModal};
pub use server::{care_reply, care_unreachable, CareAnswer, CareApi, CareServer};
pub use studio::{LibraryCarePage, LibraryCareStudio};

/// Formats a byte count into a clean human-readable storage size (`"31.4 MB"`, `"1.2 GB"`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::format_bytes;

    #[test]
    fn format_bytes_renders_readable_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(32_925_286), "31.4 MB");
        assert_eq!(format_bytes(2_147_483_648), "2.00 GB");
    }
}
