//! What stands in the place of the albums or the artists of the desktop Library while there are
//! none to show.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;
use ui::{IconAlertTriangle, ListMessage};

/// How far the read of a list from this computer got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ListRead {
    /// Over in a moment, so nothing is drawn.
    Waiting,
    Failed,
    Done,
}

/// The items of a list as last read, and whether that was in Offline Only.
pub(super) type LastRead<T> = Option<(bool, Result<Vec<T>, String>)>;

/// An empty answer from before Offline Only was switched says nothing about now. `files_failed`
/// when the local library could not be opened, so that no read will come.
pub(super) fn listed<T: Clone>(
    read: Option<&LastRead<T>>,
    offline_only: bool,
    files_failed: bool,
) -> (ListRead, Vec<T>) {
    match read {
        Some(Some((_, Ok(items)))) if !items.is_empty() => (ListRead::Done, items.clone()),
        Some(Some((offline, Ok(_)))) if *offline == offline_only => (ListRead::Done, Vec::new()),
        Some(Some((offline, Err(_)))) if *offline == offline_only => (ListRead::Failed, Vec::new()),
        _ if files_failed => (ListRead::Failed, Vec::new()),
        _ => (ListRead::Waiting, Vec::new()),
    }
}

/// Draw it for a list without items. `children` say that there are none, which is only known once
/// the list was read.
#[component]
pub(super) fn NothingListed(
    read: ListRead,
    #[props(into)] failure: String,
    trying: bool,
    on_retry: EventHandler<()>,
    children: Element,
) -> Element {
    let t = use_i18n();
    match read {
        ListRead::Waiting => rsx! {},
        ListRead::Failed => rsx! {
            ListMessage {
                icon: rsx! { IconAlertTriangle { size: 28 } },
                title: failure,
                action: t.modal_retry(),
                on_action: on_retry,
                busy: trying,
                failed: true,
            }
        },
        ListRead::Done => rsx! {
            div { class: "space-y-[16px] rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-tertiary",
                {children}
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(read: ListRead) -> String {
        #[component]
        fn Artists(read: ListRead) -> Element {
            rsx! {
                NothingListed { read, failure: "Couldn't load your artists", trying: false, on_retry: |()| {}, "No artists" }
            }
        }
        let mut dom = VirtualDom::new_with_props(Artists, ArtistsProps { read });
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn a_list_is_called_empty_only_after_it_was_read() {
        let failed = || Some(Some((false, Err("disk".to_string()))));
        let empty = |offline| Some(Some((offline, Ok(vec![]))));
        let cases: [(Option<LastRead<u8>>, bool, ListRead); 7] = [
            (None, false, ListRead::Waiting),
            (Some(None), false, ListRead::Waiting),
            (Some(None), true, ListRead::Failed),
            (failed(), false, ListRead::Failed),
            (empty(false), false, ListRead::Done),
            (empty(true), false, ListRead::Waiting),
            (Some(Some((true, Ok(vec![1])))), false, ListRead::Done),
        ];
        for (read, files_failed, says) in cases {
            assert_eq!(listed(read.as_ref(), false, files_failed).0, says, "{read:?}");
        }
        assert_eq!(listed(Some(&Some((false, Ok(vec![1, 2])))), false, false).1, [1, 2]);

        assert!(!drawn(ListRead::Waiting).contains("artists"));
        let failed = drawn(ListRead::Failed);
        assert!(failed.contains("load your artists") && failed.contains("Retry"), "{failed}");
        assert!(!failed.contains("No artists"), "{failed}");
        assert!(drawn(ListRead::Done).contains("No artists"));
    }
}
