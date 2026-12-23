//! Notifications inbox slide-over drawer and top-right actionable live toast.

use std::rc::Rc;

use chrono::{DateTime, Utc};
use dioxus::prelude::*;
use shared::notifications::{ShareNotificationPayload, UserNotificationDto};
use ui::soulbeet_i18n::{format as i18n_format, Locale, Translator};
use ui::{
    use_i18n, web_cover_art_url, ArtFallbackKind, CoverImage, IconBell, IconCheck, IconLoader,
    IconShare2, IconX,
};

use crate::auth::use_auth;
use crate::web_player::use_studio;

/// Formats an RFC 3339 timestamp into a compact locale-aware relative label.
#[allow(dead_code)]
pub(crate) fn format_relative_timestamp(rfc3339: &str) -> String {
    let locale = if dioxus::core::Runtime::try_current().is_some() {
        try_consume_context::<Signal<Locale>>()
            .map(|sig| *sig.peek())
            .unwrap_or(Locale::En)
    } else {
        Locale::En
    };
    format_relative_timestamp_in(rfc3339, locale)
}

/// Formats an RFC 3339 timestamp using an explicit [`Locale`].
pub(crate) fn format_relative_timestamp_in(rfc3339: &str, locale: Locale) -> String {
    let Ok(parsed) = DateTime::parse_from_rfc3339(rfc3339.trim()) else {
        return String::new();
    };
    let then = parsed.with_timezone(&Utc);
    let now = Utc::now();
    let delta = now.signed_duration_since(then);
    let secs = delta.num_seconds();
    if secs < 45 {
        return i18n_format::format_relative_minutes(locale, 0);
    }
    let mins = (secs / 60).max(1) as u64;
    if mins < 60 {
        return i18n_format::format_relative_minutes(locale, mins);
    }
    let hours = (mins / 60).max(1);
    if hours < 24 {
        return i18n_format::format_relative_hours(locale, hours);
    }
    let days = (hours / 24).max(1);
    if days < 7 {
        return i18n_format::format_relative_days(locale, days);
    }
    i18n_format::format_short_iso_date(locale, &then.to_rfc3339())
}

/// Renders localized `(title, body)` for a share notification payload in `t.locale()`.
pub(crate) fn render_share_notification(
    payload: &ShareNotificationPayload,
    t: Translator,
) -> (String, String) {
    let sender = {
        let s = payload.sender_username.trim();
        if s.is_empty() {
            t.notifications_someone()
        } else {
            s
        }
    };
    let lead_title = {
        let s = payload.lead_title.trim();
        if s.is_empty() {
            t.notifications_untitled_track()
        } else {
            s
        }
    };
    let lead_artist = {
        let s = payload.lead_artist.trim();
        if s.is_empty() {
            t.notifications_unknown_artist()
        } else {
            s
        }
    };
    let lead_album = {
        let s = payload.lead_album.trim();
        if s.is_empty() {
            t.notifications_album_fallback()
        } else {
            s
        }
    };
    let n = payload.track_count as u64;

    if payload.is_album {
        let title = t.notifications_share_album_title(sender);
        let body = if payload.already_owned_count > 0 {
            t.notifications_share_album_body_new_tracks(n, lead_album, lead_artist)
        } else if n > 1 {
            t.notifications_share_album_body_tracks(n, lead_album, lead_artist)
        } else {
            t.notifications_share_album_body_plain(lead_album, lead_artist)
        };
        (title, body)
    } else if n <= 1 {
        (
            t.notifications_share_track_title(sender),
            t.notifications_share_track_body(lead_title, lead_artist),
        )
    } else {
        (
            t.notifications_share_tracks_title(n, sender),
            t.notifications_share_multi_body(n - 1, lead_title),
        )
    }
}

fn localized_notification_copy(item: &UserNotificationDto, t: Translator) -> (String, String) {
    if let Some(payload) = item.share_payload() {
        render_share_notification(&payload, t)
    } else {
        (item.title.clone(), item.body.clone())
    }
}

fn focus_element(el: Option<Rc<MountedData>>) {
    if let Some(target) = el {
        spawn(async move {
            let _ = target.set_focus(true).await;
        });
    }
}

/// Right slide-over Notifications inbox mounted at `StudioShellContent` root
/// (never inside `<header overflow-hidden>`), mutually exclusive with the Transfers drawer.
#[component]
pub fn NotificationsDrawer() -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let mut studio = use_studio();

    let mut close_button = use_signal(|| None::<Rc<MountedData>>);
    let mut was_open = use_signal(|| false);
    use_effect(move || {
        let now_open = (studio.notifications_drawer_open)();
        let prev_open = *was_open.peek();
        if now_open && !prev_open {
            focus_element(close_button.peek().clone());
        } else if !now_open && prev_open && studio.shared_batch_modal.peek().is_none() {
            focus_element(studio.notifications_toggle_ref.peek().clone());
        }
        was_open.set(now_open);
    });

    let mut close_drawer = move || {
        studio.notifications_drawer_open.set(false);
    };

    let open = (studio.notifications_drawer_open)();
    let items: Vec<UserNotificationDto> = studio.notifications.read().clone();
    let loaded = (studio.notifications_loaded)();
    let unread = (studio.unread_notifications)();

    let (modal_opacity, panel_translate, visibility) = if open {
        ("opacity-100", "translate-x-0", "visible transition-opacity")
    } else {
        (
            "opacity-0",
            "translate-x-full",
            "invisible transition-[opacity,visibility]",
        )
    };

    rsx! {
        div {
            class: "fixed inset-0 z-50 flex justify-end duration-200 ease-out {modal_opacity} {visibility}",
            "inert": (!open).then_some(true),
            onkeydown: move |evt: KeyboardEvent| {
                if open && evt.key() == Key::Escape {
                    evt.prevent_default();
                    evt.stop_propagation();
                    close_drawer();
                }
            },

            // Backdrop
            div {
                class: "absolute inset-0 bg-beet-sunken/75 backdrop-blur-xs cursor-pointer",
                onclick: move |_| close_drawer(),
            }

            // Slide-over panel (only advertises role="dialog" while open)
            div {
                "data-testid": "notifications-drawer-panel",
                "inert": (!open).then_some(true),
                role: open.then_some("dialog"),
                aria_modal: open.then_some("true"),
                aria_label: "{t.notifications_title()}",
                class: "relative w-full max-w-md h-full bg-beet-surface-low border-l border-beet-border-subtle shadow-2xl flex flex-col transform transition-transform duration-200 ease-out {panel_translate} safe-top safe-bottom",

                // Header (Row 1 keeps [Bell] Notifications [N unread] + [Close] on < sm;
                // "Mark all read" moves to a full-width sub-row on < sm and stays inline on sm+.)
                div { class: "px-5 py-4 border-b border-beet-border-subtle bg-beet-sunken/40 flex flex-wrap sm:flex-nowrap items-center justify-between gap-x-2.5 gap-y-2.5 shrink-0",
                    div { class: "order-1 flex items-center gap-2.5 min-w-0 flex-1",
                        div { class: "w-8 h-8 rounded-[10px] bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text flex items-center justify-center shrink-0",
                            IconBell { size: 16 }
                        }
                        div { class: "min-w-0",
                            div { class: "flex items-center gap-2",
                                h2 { class: "text-[16px] font-semibold tracking-[-0.01em] text-beet-text-primary leading-tight whitespace-nowrap",
                                    "{t.notifications_title()}"
                                }
                                if unread > 0 {
                                    span { class: "px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text tabular-nums-mono text-[11px] font-semibold shrink-0",
                                        "{t.notifications_unread_badge(unread)}"
                                    }
                                }
                            }
                        }
                    }

                    if unread > 0 {
                        button {
                            r#type: "button",
                            class: "order-3 sm:order-2 w-full sm:w-auto min-h-[44px] sm:min-h-[36px] px-3 sm:px-2.5 rounded-[10px] sm:rounded-[8px] bg-beet-surface sm:bg-transparent border border-beet-border-subtle sm:border-transparent text-[13px] sm:text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors inline-flex items-center justify-center gap-1.5 cursor-pointer shrink-0",
                            onclick: move |_| {
                                studio.mark_all_notifications_read_local();
                                let mut s = studio;
                                spawn(async move {
                                    if let Ok(resp) = auth
                                        .call(api::mark_notifications_read(Vec::new(), true, None))
                                        .await
                                    {
                                        s.unread_notifications.set(resp.unread_count);
                                    }
                                });
                            },
                            IconCheck { size: 13 }
                            span { "{t.notifications_mark_all_read()}" }
                        }
                    }

                    button {
                        r#type: "button",
                        aria_label: "{t.notifications_close_aria()}",
                        onmounted: move |evt| close_button.set(Some(evt.data())),
                        class: "order-2 sm:order-3 min-w-[44px] min-h-[44px] sm:min-w-[36px] sm:min-h-[36px] w-[44px] h-[44px] sm:w-[36px] sm:h-[36px] rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer shrink-0",
                        onclick: move |_| close_drawer(),
                        IconX { size: 18 }
                    }
                }

                // Body
                div { class: "flex-1 min-h-0 overflow-y-auto studio-scrollbar p-4 space-y-2.5",
                    if !loaded && items.is_empty() {
                        div { class: "py-12 flex flex-col items-center justify-center gap-3 text-beet-text-secondary",
                            IconLoader { size: 20, class: "text-beet-accent-text animate-spin".to_string() }
                            p { class: "text-[13px]", "{t.notifications_loading()}" }
                        }
                    } else if items.is_empty() {
                        div { class: "py-14 px-6 flex flex-col items-center justify-center text-center space-y-3",
                            div { class: "w-12 h-12 rounded-2xl bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary flex items-center justify-center",
                                IconBell { size: 22 }
                            }
                            div { class: "space-y-1 max-w-[26ch]",
                                p { class: "text-[15px] font-semibold text-beet-text-primary",
                                    "{t.notifications_empty_title()}"
                                }
                                p { class: "text-[13px] leading-[1.45] text-beet-text-secondary",
                                    "{t.notifications_empty_subtitle()}"
                                }
                            }
                        }
                    } else {
                        for item in items {
                            {
                                let id = item.id.clone();
                                let id_for_click = id.clone();
                                let id_for_dismiss = id.clone();
                                let is_unread = item.is_unread();
                                let payload = item.share_payload();
                                let (item_title, item_body) = localized_notification_copy(&item, t);
                                let batch_id = payload.as_ref().map(|p| p.batch_id.clone());
                                let cover_url = payload
                                    .as_ref()
                                    .and_then(|p| p.cover_art_id.as_deref())
                                    .filter(|cid| !cid.trim().is_empty())
                                    .map(|cid| web_cover_art_url(cid, 128));
                                let fallback_kind = if payload.as_ref().is_some_and(|p| p.is_album) {
                                    ArtFallbackKind::Album
                                } else {
                                    ArtFallbackKind::Track
                                };
                                let rel_time = format_relative_timestamp_in(&item.created_at, t.locale());
                                let card_cls = if is_unread {
                                    "bg-beet-surface border-beet-accent/35 hover:border-beet-accent/55 hover:bg-beet-surface-high"
                                } else {
                                    "bg-beet-surface-low border-beet-border-subtle hover:border-beet-border-default hover:bg-beet-surface"
                                };
                                let clickable = batch_id.is_some();

                                let id_for_key = id.clone();
                                let batch_id_for_key = batch_id.clone();
                                rsx! {
                                    div {
                                        key: "notif-{id}",
                                        class: "group relative rounded-[12px] border p-3 transition-colors flex items-start gap-3 {card_cls}",
                                        div {
                                            role: clickable.then_some("button"),
                                            tabindex: clickable.then_some("0"),
                                            class: if clickable {
                                                "flex items-start gap-3 flex-1 min-w-0 text-left cursor-pointer"
                                            } else {
                                                "flex items-start gap-3 flex-1 min-w-0 text-left"
                                            },
                                            onkeydown: move |evt: KeyboardEvent| {
                                                let is_space = matches!(
                                                    evt.key(),
                                                    Key::Character(ref s) if s == " "
                                                );
                                                if clickable && (evt.key() == Key::Enter || is_space) {
                                                    evt.prevent_default();
                                                    if is_unread {
                                                        studio.mark_notification_read_local(&id_for_key);
                                                        let mut s = studio;
                                                        let nid = id_for_key.clone();
                                                        spawn(async move {
                                                            if let Ok(resp) = auth
                                                                .call(api::mark_notifications_read(
                                                                    vec![nid],
                                                                    false,
                                                                    None,
                                                                ))
                                                                .await
                                                            {
                                                                s.unread_notifications.set(resp.unread_count);
                                                            }
                                                        });
                                                    }
                                                    if let Some(bid) = batch_id_for_key.clone() {
                                                        studio.open_shared_batch(
                                                            bid,
                                                            Some(id_for_key.clone()),
                                                            None,
                                                        );
                                                    }
                                                }
                                            },
                                            onclick: move |_| {
                                                if is_unread {
                                                    studio.mark_notification_read_local(&id_for_click);
                                                    let mut s = studio;
                                                    let nid = id_for_click.clone();
                                                    spawn(async move {
                                                        if let Ok(resp) = auth
                                                            .call(api::mark_notifications_read(
                                                                vec![nid],
                                                                false,
                                                                None,
                                                            ))
                                                            .await
                                                        {
                                                            s.unread_notifications.set(resp.unread_count);
                                                        }
                                                    });
                                                }
                                                if let Some(bid) = batch_id.clone() {
                                                    studio.open_shared_batch(
                                                        bid,
                                                        Some(id_for_click.clone()),
                                                        None,
                                                    );
                                                }
                                            },
                                            // Thumbnail / Icon
                                            div { class: "w-11 h-11 rounded-[8px] overflow-hidden shrink-0 bg-beet-sunken border border-beet-border-subtle flex items-center justify-center",
                                                if cover_url.is_some() {
                                                    CoverImage {
                                                        src: cover_url,
                                                        alt: item_title.clone(),
                                                        kind: fallback_kind,
                                                        icon_size: 18,
                                                    }
                                                } else {
                                                    IconShare2 { size: 17, class: "text-beet-accent-text".to_string() }
                                                }
                                            }

                                            // Text column
                                            div { class: "min-w-0 flex-1 space-y-0.5",
                                                div { class: "flex items-center gap-1.5 min-w-0",
                                                    if is_unread {
                                                        span {
                                                            aria_label: "{t.notifications_unread_dot_aria()}",
                                                            class: "w-2 h-2 rounded-full bg-beet-accent-solid shrink-0",
                                                        }
                                                    }
                                                    p { class: "text-[13.5px] font-semibold text-beet-text-primary leading-snug truncate",
                                                        "{item_title}"
                                                    }
                                                }
                                                if !item_body.trim().is_empty() {
                                                    p { class: "text-[12.5px] text-beet-text-secondary leading-[1.4] line-clamp-2",
                                                        "{item_body}"
                                                    }
                                                }
                                                if !rel_time.is_empty() {
                                                    p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary pt-0.5",
                                                        "{rel_time}"
                                                    }
                                                }
                                            }
                                        }

                                        // Dismiss button
                                        button {
                                            r#type: "button",
                                            aria_label: "{t.notifications_dismiss_aria()}",
                                            title: "{t.notifications_dismiss()}",
                                            class: "w-11 h-11 sm:w-8 sm:h-8 rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer shrink-0 -mr-1.5 sm:-mr-1 -mt-1 sm:-mt-0.5",
                                            onclick: move |evt| {
                                                evt.stop_propagation();
                                                studio.dismiss_notification_local(&id_for_dismiss);
                                                let mut s = studio;
                                                let nid = id_for_dismiss.clone();
                                                spawn(async move {
                                                    if let Ok(resp) = auth
                                                        .call(api::dismiss_notifications(
                                                            vec![nid],
                                                            false,
                                                        ))
                                                        .await
                                                    {
                                                        s.unread_notifications.set(resp.unread_count);
                                                    }
                                                });
                                            },
                                            IconX { size: 14 }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Top-right clickable live notification toast mounted at `StudioShellContent` root
/// separate from the passive confirmations and the bottom Undo action.
#[component]
pub fn LiveNotificationToast() -> Element {
    let t = use_i18n();
    let mut studio = use_studio();

    // Shell-scoped 6s auto-dismiss for incoming live share notifications.
    use_effect(move || {
        let gen = (studio.live_notification_toast_gen)();
        if studio.live_notification_toast.peek().is_none() {
            return;
        }
        spawn(async move {
            ui::sleep_ms(6000).await;
            if *studio.live_notification_toast_gen.peek() == gen {
                studio.live_notification_toast.set(None);
            }
        });
    });

    let Some(toast) = studio.live_notification_toast.read().clone() else {
        return rsx! {};
    };

    let (toast_title, toast_body) = if toast.count == 1 {
        toast
            .notification_id
            .as_deref()
            .and_then(|nid| {
                studio
                    .notifications
                    .read()
                    .iter()
                    .find(|n| n.id == nid)
                    .map(|n| localized_notification_copy(n, t))
            })
            .unwrap_or_else(|| (toast.title.clone(), toast.body.clone()))
    } else if toast.title.contains("shared") {
        let sender = if toast.sender == "Someone" || toast.sender.trim().is_empty() {
            t.notifications_someone()
        } else {
            toast.sender.as_str()
        };
        (
            t.notifications_toast_shared_items(toast.count as u64, sender),
            t.notifications_toast_click_to_open().to_string(),
        )
    } else {
        (
            t.notifications_toast_new_count(toast.count as u64),
            t.notifications_toast_ready_to_preview().to_string(),
        )
    };

    let open_target = {
        let batch_id = toast.batch_id.clone();
        let notification_id = toast.notification_id.clone();
        let count = toast.count;
        move || {
            if count == 1 {
                if let Some(bid) = batch_id.clone() {
                    studio.open_shared_batch(bid, notification_id.clone(), None);
                    return;
                }
            }
            studio.dismiss_live_notification_toast();
            if !*studio.notifications_drawer_open.peek() {
                studio.toggle_notifications_drawer();
            }
        }
    };
    let mut open_from_card = open_target.clone();
    let mut open_from_cta = open_target;

    rsx! {
        div {
            "data-testid": "live-notification-toast",
            class: "fixed top-[calc(60px+0.75rem+env(safe-area-inset-top,0px))] lg:top-[calc(56px+0.75rem)] right-4 z-40 max-w-[calc(100vw-2rem)] sm:max-w-sm w-full sm:w-auto",
            div {
                role: "status",
                aria_live: "polite",
                class: "rounded-[14px] bg-beet-surface-high border border-beet-accent/45 shadow-2xl p-3 flex items-center gap-3 hover:border-beet-accent/70 transition-colors cursor-pointer",
                onclick: move |_| open_from_card(),

                div { class: "w-9 h-9 rounded-[10px] bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text flex items-center justify-center shrink-0",
                    IconBell { size: 17 }
                }

                div { class: "min-w-0 flex-1 space-y-0.5",
                    p { class: "text-[13px] font-semibold text-beet-text-primary leading-snug truncate",
                        "{toast_title}"
                    }
                    if !toast_body.trim().is_empty() {
                        p { class: "text-[12px] text-beet-text-secondary leading-snug truncate",
                            "{toast_body}"
                        }
                    }
                }

                button {
                    r#type: "button",
                    class: "min-h-[44px] sm:min-h-[32px] px-3.5 sm:px-3 rounded-full bg-beet-accent-solid hover:brightness-110 text-beet-text-primary text-[12px] font-semibold transition-[filter] inline-flex items-center justify-center cursor-pointer shrink-0",
                    onclick: move |evt| {
                        evt.stop_propagation();
                        open_from_cta();
                    },
                    "{t.notifications_view()}"
                }

                button {
                    r#type: "button",
                    aria_label: "{t.notifications_dismiss_aria()}",
                    class: "w-11 h-11 sm:w-8 sm:h-8 rounded-full inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer shrink-0 -mr-1",
                    onclick: move |evt| {
                        evt.stop_propagation();
                        studio.dismiss_live_notification_toast();
                    },
                    IconX { size: 14 }
                }
            }
        }
    }
}
