use dioxus::prelude::*;
use shared::backends::{BackendMeta, Delivery};
use soulbeet_i18n::use_i18n;

/// `LOSSY · {NAME}` for a backend that delivers lossy files only; nothing for any other.
#[component]
pub fn LossyChip(meta: &'static BackendMeta) -> Element {
    let t = use_i18n();
    if meta.delivery != Delivery::LossyOnly {
        return rsx! {};
    }
    let name = meta.name.to_uppercase();
    rsx! {
        span {
            class: "text-[11px] tabular-nums-mono px-1.5 py-0.5 rounded-[6px] border bg-beet-gold-surface text-beet-gold border-beet-gold/35 uppercase shrink-0",
            title: t.modal_lossy_only_title(),
            "{t.modal_lossy_chip(&name)}"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::backends::{Switch, SLSKD};

    static YOUTUBE: BackendMeta = BackendMeta {
        id: "ytdlp",
        name: "YouTube Music",
        delivery: Delivery::LossyOnly,
        switch: Switch::AdminToggle,
        ..SLSKD
    };

    fn render(meta: &'static BackendMeta) -> String {
        let mut dom = VirtualDom::new_with_props(
            |meta: &'static BackendMeta| rsx! { LossyChip { meta } },
            meta,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn only_a_lossy_backend_gets_the_chip() {
        let html = render(&YOUTUBE);
        assert!(html.contains(">LOSSY · YOUTUBE MUSIC</span>"), "{html}");
        assert!(html.contains("bg-beet-gold-surface"), "{html}");
        assert!(html.contains("text-beet-gold"), "{html}");
        assert!(html.contains("rounded-[6px]"), "{html}");
        assert!(html.contains("text-[11px]"), "{html}");
        assert!(!render(&SLSKD).contains("LOSSY"));
    }
}
