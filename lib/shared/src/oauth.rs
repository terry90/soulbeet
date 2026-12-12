//! The OAuth authorize path, shared by the server and the login page that
//! sends the browser back to it after sign-in.

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};

/// Where an app sends the browser to ask the user for access.
pub const AUTHORIZE_PATH: &str = "/oauth/authorize";

/// The Web PWA share target path that can survive a login redirect.
pub const SHARE_CAPTURE_PATH: &str = "/share-capture";

/// The shared-batch deep-link path prefix that can survive a login redirect.
pub const SHARED_BATCH_PATH_PREFIX: &str = "/shared/";

/// The login page a signed-out browser is sent to from AUTHORIZE_PATH, with
/// the request to come back to as its query. It is not `/login` itself: the
/// router writes a `?` after any route that declares a query, even an empty
/// one, so a plain `/login` could not stay as it is.
pub const LOGIN_RETURN_PATH: &str = "/login/return";

const RETURN_TO: &str = "return_to=";

/// Everything but the RFC 3986 unreserved bytes.
const RETURN_TO_VALUE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// LOGIN_RETURN_PATH with `back` as the request to come back to.
pub fn login_return_location(back: &str) -> String {
    format!("{LOGIN_RETURN_PATH}?{}", return_to_query(back))
}

/// The query of LOGIN_RETURN_PATH for `back`. Every byte of `back` but the
/// unreserved ones is percent-encoded, so percent-decoding the whole query
/// once, as the router does before it hands the query over, gives
/// `return_to=` and `back` exactly, `&` and `%26` included.
pub fn return_to_query(back: &str) -> String {
    format!("{RETURN_TO}{}", utf8_percent_encode(back, RETURN_TO_VALUE))
}

/// The request to come back to in a LOGIN_RETURN_PATH query that has been
/// percent-decoded once: all that follows a leading `return_to=`. It is
/// not split on `&`, which may belong to the request.
pub fn return_to_in(decoded_query: &str) -> Option<&str> {
    decoded_query.strip_prefix(RETURN_TO)
}

fn is_safe_path_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// `raw` when it is AUTHORIZE_PATH or SHARE_CAPTURE_PATH alone or followed by
/// "?query", or `/shared/<safe_id>` (optionally followed by `?notif=<safe_id>`),
/// with no ASCII control character, space, '#' or '\'. Anything else could leave
/// Soulful.
pub fn accepted_return_to(raw: &str) -> Option<&str> {
    let unsafe_byte = |b: u8| b.is_ascii_control() || matches!(b, b' ' | b'#' | b'\\');
    if raw.bytes().any(unsafe_byte) {
        return None;
    }

    if let Some(after_shared) = raw.strip_prefix(SHARED_BATCH_PATH_PREFIX) {
        let (batch_id, query) = match after_shared.split_once('?') {
            Some((id, q)) => (id, Some(q)),
            None => (after_shared, None),
        };
        if !is_safe_path_id(batch_id) {
            return None;
        }
        if let Some(q) = query {
            let notif_id = q.strip_prefix("notif=")?;
            if !is_safe_path_id(notif_id) {
                return None;
            }
        }
        return Some(raw);
    }

    let rest = raw
        .strip_prefix(AUTHORIZE_PATH)
        .or_else(|| raw.strip_prefix(SHARE_CAPTURE_PATH))?;
    if !(rest.is_empty() || rest.starts_with('?')) {
        return None;
    }
    Some(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_authorize_and_share_capture_paths_are_return_targets() {
        for ok in [
            "/oauth/authorize",
            "/oauth/authorize?client_id=dcr_x&state=a%26b",
            "/share-capture",
            "/share-capture?url=https%3A%2F%2Fopen.spotify.com%2Ftrack%2F4cOdK2wGLETKBW3PvgPWqT",
            "/share-capture?title=Song&text=Check+this&url=https%3A%2F%2Fdeezer.com%2Ftrack%2F1",
            "/shared/123e4567-e89b-12d3-a456-426614174000",
            "/shared/batch_42-abc",
            "/shared/123e4567-e89b-12d3-a456-426614174000?notif=987e6543-e21b-12d3-a456-426614174999",
        ] {
            assert_eq!(accepted_return_to(ok), Some(ok), "{ok:?}");
        }
        for bad in [
            "",
            "/",
            "/settings",
            "//evil.example/oauth/authorize",
            "//evil.example/share-capture",
            "//evil.example/shared/abc",
            "https://evil.example/oauth/authorize",
            "https://evil.example/share-capture",
            "https://evil.example/shared/abc",
            "/oauth/authorize/../settings",
            "/oauth/authorizex",
            "/oauth/authorize#x",
            "/share-capture/../settings",
            "/share-capturex",
            "/share-capture#x",
            "/share-capture?url=a b",
            "/\\evil.example",
            " /oauth/authorize",
            "/oauth/authorize\n",
            "/oauth/authorize?a=\t",
            "/oauth%2Fauthorize",
            "/oauth/authorize?x=\\y",
            // /shared/<id> edge cases and traversal / injection attempts
            "/shared",
            "/shared/",
            "/shared//abc",
            "/shared/..",
            "/shared/../settings",
            "/shared/abc/def",
            "/shared/abc%2fdef",
            "/shared/abc%2Fdef",
            "/shared/abc%2e%2e",
            "/shared/abc.def",
            "/shared/abc\\def",
            "/shared/abc#frag",
            "/shared/abc def",
            "/shared/abc\n",
            "/shared/abc?",
            "/shared/abc?notif=",
            "/shared/abc?notif=bad%2f",
            "/shared/abc?notif=1&extra=2",
            "/shared/abc?other=1",
            "/shared/abc?notif=1#frag",
            "/sharedx/abc",
        ] {
            assert_eq!(accepted_return_to(bad), None, "{bad:?}");
        }
        let too_long = format!("/shared/{}", "a".repeat(129));
        assert_eq!(accepted_return_to(&too_long), None);
        let too_long_notif = format!("/shared/ok?notif={}", "a".repeat(129));
        assert_eq!(accepted_return_to(&too_long_notif), None);
    }

    #[test]
    fn one_decoding_of_the_query_gives_the_request_back() {
        let back = "/oauth/authorize?client_id=dcr_e2e&state=a%26b";
        let query = return_to_query(back);
        assert_eq!(
            query,
            "return_to=%2Foauth%2Fauthorize%3Fclient_id%3Ddcr_e2e%26state%3Da%2526b"
        );
        let decoded = percent_encoding::percent_decode_str(&query)
            .decode_utf8()
            .unwrap();
        assert_eq!(return_to_in(&decoded), Some(back));
        assert_eq!(
            login_return_location(back),
            format!("/login/return?{query}")
        );
    }

    #[test]
    fn every_byte_survives_the_round_trip() {
        let back = "/oauth/authorize?a=%2B+ &b=#?/\\é%%25";
        let query = return_to_query(back);
        assert!(query[RETURN_TO.len()..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~%".contains(&b)));
        let decoded = percent_encoding::percent_decode_str(&query)
            .decode_utf8()
            .unwrap();
        assert_eq!(return_to_in(&decoded), Some(back));
    }

    #[test]
    fn a_query_without_return_to_has_no_request() {
        assert_eq!(return_to_in(""), None);
        assert_eq!(return_to_in("x=1&return_to=/oauth/authorize"), None);
    }
}
