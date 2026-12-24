//! What a message about shared music says, the same in the list, on the card and in a window.

use shared::notifications::UserNotificationDto;
use soulbeet_i18n::{format as i18n_format, Locale, Translator};

/// "Mina" is set apart from "shared an album", wherever it stands in the sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Said {
    pub before: String,
    pub sender: String,
    pub after: String,
    pub title: String,
    pub artist: String,
}

impl Said {
    pub fn sentence(&self) -> String {
        format!("{}{}{}", self.before, self.sender, self.after)
    }

    /// Everything but the sentence, on one line.
    pub fn music(&self) -> String {
        if self.artist.is_empty() {
            self.title.clone()
        } else {
            format!("{} · {}", self.title, self.artist)
        }
    }
}

fn or(text: &str, instead: &str) -> String {
    match text.trim() {
        "" => instead.to_string(),
        text => text.to_string(),
    }
}

pub(super) fn say(message: &UserNotificationDto, t: Translator) -> Said {
    let Some(share) = message.share_payload() else {
        return Said {
            before: message.title.clone(),
            sender: String::new(),
            after: String::new(),
            title: message.body.clone(),
            artist: String::new(),
        };
    };
    let sender = or(&share.sender_username, t.notifications_someone());
    let songs = share.track_count as u64;
    let lead = or(&share.lead_title, t.notifications_untitled_track());
    let (sentence, title) = if share.is_album {
        (
            t.notifications_share_album_title(&sender),
            or(&share.lead_album, t.notifications_album_fallback()),
        )
    } else if songs <= 1 {
        (t.notifications_share_track_title(&sender), lead)
    } else {
        (
            t.notifications_share_tracks_title(songs, &sender),
            t.notifications_share_multi_body(songs - 1, &lead),
        )
    };
    let (before, after) = sentence
        .split_once(sender.as_str())
        .map(|(before, after)| (before.to_string(), after.to_string()))
        .unwrap_or_default();
    Said {
        before,
        sender,
        after,
        title,
        artist: or(&share.lead_artist, t.notifications_unknown_artist()),
    }
}

/// How long ago, and from a week on the day.
pub fn share_age(rfc3339: &str, locale: Locale) -> String {
    let Ok(then) = chrono::DateTime::parse_from_rfc3339(rfc3339.trim()) else {
        return String::new();
    };
    let ago = chrono::Utc::now().signed_duration_since(then);
    let minutes = ago.num_minutes().max(0) as u64;
    match (minutes / 60, minutes / (60 * 24)) {
        (0, _) => i18n_format::format_relative_minutes(locale, minutes),
        (hours, 0) => i18n_format::format_relative_hours(locale, hours),
        (_, days @ 1..=6) => i18n_format::format_relative_days(locale, days),
        _ => i18n_format::format_short_iso_date(locale, &then.to_utc().to_rfc3339()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::notifications::testing::{message, share};
    use shared::notifications::ShareNotificationPayload;

    fn said(change: impl FnOnce(&mut ShareNotificationPayload), locale: Locale) -> [String; 5] {
        let mut payload = share("Mina", "Night Garden", "Hollow Pines");
        change(&mut payload);
        let said = say(&message("n-1", &payload), Translator(locale));
        [
            said.before,
            said.sender,
            said.after,
            said.title,
            said.artist,
        ]
    }

    #[test]
    fn a_message_names_who_shared_what() {
        for (locale, is_album, songs, expected) in [
            (
                Locale::En,
                true,
                9,
                [
                    "",
                    "Mina",
                    " shared an album",
                    "Night Garden",
                    "Hollow Pines",
                ],
            ),
            (
                Locale::En,
                false,
                1,
                ["", "Mina", " shared a song", "Night Garden", "Hollow Pines"],
            ),
            (
                Locale::En,
                false,
                3,
                [
                    "",
                    "Mina",
                    " shared 3 songs",
                    "Night Garden and 2 more",
                    "Hollow Pines",
                ],
            ),
        ] {
            let said = said(
                |share| {
                    share.is_album = is_album;
                    share.track_count = songs;
                },
                locale,
            );
            assert_eq!(said, expected);
        }
    }

    #[test]
    fn what_a_share_does_not_say_gets_a_word_of_its_own() {
        let empty = |share: &mut ShareNotificationPayload| {
            share.sender_username = " ".into();
            share.lead_album.clear();
            share.lead_artist.clear();
        };
        assert_eq!(
            said(empty, Locale::En)[1..],
            ["Someone", " shared an album", "Album", "Unknown Artist"]
        );
    }

    #[test]
    fn the_name_is_found_in_every_language() {
        for locale in Locale::ALL {
            let [before, sender, after, ..] = said(|_| {}, *locale);
            assert_eq!(sender, "Mina");
            assert!(!format!("{before}{after}").trim().is_empty(), "{locale:?}");
        }
    }

    #[test]
    fn an_age_becomes_a_day_after_a_week() {
        let ago = |minutes: i64| {
            let then = chrono::Utc::now() - chrono::Duration::minutes(minutes);
            share_age(&then.to_rfc3339(), Locale::En)
        };
        assert_eq!(ago(-3), "just now");
        assert_eq!(ago(13), "13 min ago");
        assert_eq!(ago(125), "2 hours ago");
        assert_eq!(ago(60 * 24 * 6), "6 days ago");
        assert!(!ago(60 * 24 * 7).contains("ago"));
        assert_eq!(share_age("soon", Locale::En), "");
        assert_eq!(
            share_age(&chrono::Utc::now().to_rfc3339(), Locale::Ru),
            "только что"
        );
    }
}
