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
    /// None is switched on.
    NoneOn,
}

/// The services to ask among those that are on. `on` is None when nobody could say which are.
pub fn services_to_ask<S: AsRef<str>>(on: Option<&[S]>, takes_lossy: bool, direct: bool) -> Asked {
    let Some(on) = on else {
        return Asked {
            services: vec![crate::slskd::BACKEND_ID.to_string()],
            left_out: None,
        };
    };
    let able: Vec<&str> = (on.iter().map(AsRef::as_ref))
        .filter(|id| !direct || supports_direct_search(id))
        .collect();
    let taken = |id: &&str| takes_lossy || delivery(id) != Delivery::LossyOnly;
    let services: Vec<&str> = able.iter().copied().filter(taken).collect();
    Asked {
        left_out: match (able.len(), services.len()) {
            _ if on.is_empty() => Some(LeftOut::NoneOn),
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
        let asked = services_to_ask(Some(on), takes_lossy, direct);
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
        let asked = services_to_ask::<String>(None, false, false);
        assert_eq!(asked.services, [SOULSEEK]);
        assert_eq!(asked.left_out, None);
    }

    #[test]
    fn nobody_is_asked_when_no_service_is_on() {
        assert_eq!(asked(&[], true, false), (vec![], Some(LeftOut::NoneOn)));
        assert_eq!(asked(&[], true, true), (vec![], Some(LeftOut::NoneOn)));
    }
}
