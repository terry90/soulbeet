use dioxus::prelude::*;
use shared::download::AutoDownloadEvent;

#[derive(Clone, Copy)]
pub struct SearchReset(pub Signal<u32>);

#[derive(Clone, Copy)]
pub struct SearchPrefill(pub Signal<Option<(String, String)>>);

/// What the server said about automatic downloads and nobody has taken yet.
#[derive(Clone, Copy)]
pub struct AutoDownloadSignal(pub Signal<Vec<AutoDownloadEvent>>);
