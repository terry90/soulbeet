//! What a reader hears of a search of the sources.

use futures::FutureExt;

use super::*;

/// Runs what is pending and takes down each text that comes into the region a reader listens to.
fn listen(dom: &mut VirtualDom, region: &mut String) -> Vec<String> {
    let mut heard = Vec::new();
    loop {
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        let page = html(dom);
        assert!(page.matches("role=\"status\"").count() <= 1, "{page}");
        let says = (page.split_once("role=\"status\""))
            .map(|(_, rest)| rest[1..].split_once("</p>").unwrap().0.to_string())
            .unwrap_or_default();
        if says != *region {
            heard.extend((!says.is_empty()).then(|| says.clone()));
            *region = says;
        }
        if dom.wait_for_work().now_or_never().is_none() {
            return heard;
        }
    }
}

#[tokio::test]
async fn each_end_of_a_direct_search_is_heard_once() {
    type Services = &'static [&'static str];
    let ends: [(&str, Services, Services, bool); 6] = [
        ("2 sources", &[], &[], false),
        (
            "1 source · Internet Archive is unavailable",
            &[ARCHIVE],
            &[],
            false,
        ),
        (
            "1 source · Internet Archive is unavailable",
            &[],
            &[ARCHIVE],
            false,
        ),
        ("Sources took too long. ", &[], &[SOULSEEK, ARCHIVE], false),
        (
            "Couldn’t reach the sources. ",
            &[SOULSEEK, ARCHIVE],
            &[],
            false,
        ),
        ("No results found", &[], &[], true),
    ];
    for (words, silent, late, nothing) in ends {
        let mut dom = page(false);
        SILENT.set(silent.to_vec());
        LATE.set(late.to_vec());
        NOTHING.set(nothing);
        let mut region = String::new();
        let query = DownloadQuery::direct("driftwood", shared::download::DirectSearchScope::Files);
        let pick = PICK.with_borrow(|pick| pick.unwrap());
        for again in [false, true] {
            HOLD_SEARCHES.set(true);
            dom.in_scope(ScopeId::ROOT, || match again {
                true => pick.search_again(),
                false => pick.open(query.clone(), vec![]),
            });
            assert_eq!(
                listen(&mut dom, &mut region),
                ["Searching sources…"],
                "{words}"
            );
            HOLD_SEARCHES.set(false);
            wake();
            let heard = listen(&mut dom, &mut region);
            assert!(
                matches!(&heard[..], [once] if once.starts_with(words)),
                "{words}: {heard:?}"
            );
        }
    }
}
