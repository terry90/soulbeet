//! Which services a search for sources asks.

use crate::backends::{delivery, supports_direct_search, Delivery};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// Their backend ids.
    pub services: Vec<String>,
    pub left_out: Option<LeftOut>,
}

/// Why some of the services are not asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftOut {
    /// They have lossy files only, which the listener never takes.
    Lossy,
    /// None of them can look for a text.
    NoDirectSearch,
}

/// The services to ask among those that are on. `on` is empty when nobody could say which are.
pub fn services_to_ask<'a>(
    on: impl IntoIterator<Item = &'a str>,
    takes_lossy: bool,
    direct: bool,
) -> Asked {
    let on: Vec<&str> = on.into_iter().collect();
    if on.is_empty() {
        return Asked {
            services: vec![crate::slskd::BACKEND_ID.to_string()],
            left_out: None,
        };
    }
    let able: Vec<&str> = (on.into_iter())
        .filter(|id| !direct || supports_direct_search(id))
        .collect();
    let taken = |id: &&str| takes_lossy || delivery(id) != Delivery::LossyOnly;
    let services: Vec<&str> = able.iter().copied().filter(taken).collect();
    Asked {
        left_out: match (able.len(), services.len()) {
            (0, _) => Some(LeftOut::NoDirectSearch),
            (able, asked) if asked < able => Some(LeftOut::Lossy),
            _ => None,
        },
        services: services.into_iter().map(str::to_string).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOULSEEK: &str = crate::slskd::BACKEND_ID;
    const ARCHIVE: &str = crate::archive::BACKEND_ID;
    const YOUTUBE: &str = crate::ytdlp::BACKEND_ID;

    fn asked(on: &[&str], takes_lossy: bool, direct: bool) -> (Vec<String>, Option<LeftOut>) {
        let asked = services_to_ask(on.iter().copied(), takes_lossy, direct);
        (asked.services, asked.left_out)
    }

    #[test]
    fn a_listener_who_never_takes_lossy_files_is_not_offered_them() {
        let on = [SOULSEEK, YOUTUBE];
        assert_eq!(
            asked(&on, true, false),
            (on.map(String::from).to_vec(), None)
        );
        let lossless = vec![SOULSEEK.to_string()];
        assert_eq!(asked(&on, false, false), (lossless, Some(LeftOut::Lossy)));
        assert_eq!(
            asked(&[YOUTUBE], false, false),
            (vec![], Some(LeftOut::Lossy))
        );
    }

    #[test]
    fn a_text_is_only_looked_for_where_that_works() {
        let on = [SOULSEEK, YOUTUBE, ARCHIVE];
        let able = vec![SOULSEEK.to_string(), ARCHIVE.to_string()];
        assert_eq!(asked(&on, true, true), (able, None));
        assert_eq!(
            asked(&[YOUTUBE], true, true),
            (vec![], Some(LeftOut::NoDirectSearch))
        );
    }

    #[test]
    fn soulseek_is_asked_when_nobody_can_say_what_is_on() {
        assert_eq!(asked(&[], false, false), (vec![SOULSEEK.to_string()], None));
    }
}
