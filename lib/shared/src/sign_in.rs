//! What a refused sign-in tells a client beside its English text.

use serde::{Deserialize, Serialize};

/// The part of a refused sign-in a client can act on in its own words, so it
/// never has to show the server's. Sent as the error's `data`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum SignInRefusal {
    /// Too many attempts: the next one is looked at after this many seconds.
    Wait { seconds: u32 },
    /// The session cookie only travels over HTTPS.
    HttpsRequired,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_keeps_its_wire_form() {
        for (refusal, wire) in [
            (
                SignInRefusal::Wait { seconds: 30 },
                serde_json::json!({"reason": "wait", "seconds": 30}),
            ),
            (
                SignInRefusal::HttpsRequired,
                serde_json::json!({"reason": "https_required"}),
            ),
        ] {
            assert_eq!(serde_json::to_value(refusal).unwrap(), wire);
            assert_eq!(
                serde_json::from_value::<SignInRefusal>(wire).unwrap(),
                refusal
            );
        }
    }
}
