//! Login-failure classification (sabnzbd's penalty matrix, spec section 4.4).

use std::time::Duration;

use fenzbd_nntp::{AuthError, Error};

/// What to do after a failed connect/login.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Verdict {
    /// Network trouble; retry with backoff, counts as a bad connection.
    Transient,
    /// The server's connection limit is reached. Not a server fault: wait, but do not
    /// deactivate (unless the server is optional).
    TooManyConnections { wait: Duration, reason: String },
    /// The server is unusable for `wait`.
    Block { wait: Duration, reason: String },
}

const fn minutes(m: f64) -> Duration {
    Duration::from_millis((m * 60_000.0) as u64)
}

const UNKNOWN: Duration = minutes(3.0);
const PENALTY_502: Duration = minutes(5.0);
const PENALTY_LONG: Duration = minutes(10.0);
const VERY_SHORT: Duration = minutes(0.1);

fn clues_login(msg: &str) -> bool {
    let t = msg.to_ascii_lowercase();
    ["username", "password", "invalid", "authen", "access denied"]
        .iter()
        .any(|c| t.contains(c))
}

fn clues_pay(msg: &str) -> bool {
    let t = msg.to_ascii_lowercase();
    ["credits", "paym", "expired", "exceeded", "quota"]
        .iter()
        .any(|c| t.contains(c))
}

/// Penalty for a negative reply with `code` and `msg` (steps 3-6 of the matrix).
fn by_code(code: u16, msg: &str) -> Duration {
    if matches!(code, 452 | 481 | 482 | 381) || (matches!(code, 500 | 502) && clues_login(msg)) {
        PENALTY_LONG
    } else if matches!(code, 502 | 482) {
        if clues_pay(msg) {
            PENALTY_LONG
        } else {
            PENALTY_502
        }
    } else if code == 400 {
        VERY_SHORT
    } else {
        UNKNOWN
    }
}

/// Terse, SABnzbd-style penalty reason: the raw reply (`481 too many connections`), without
/// any prose around it. Errors that carry no reply fall back to their `Display`.
pub(crate) fn short_reason(err: &Error) -> String {
    let (code, message) = match err {
        Error::Rejected { code, message }
        | Error::TooManyConnections { code, message }
        | Error::TooManyIps { code, message }
        | Error::Auth(
            AuthError::Rejected { code, message }
            | AuthError::AccessDenied { code, message }
            | AuthError::Unexpected { code, message },
        ) => (*code, message.trim()),
        other => return other.to_string(),
    };
    if message.is_empty() {
        code.to_string()
    } else {
        format!("{code} {message}")
    }
}

pub(crate) fn classify(err: &Error) -> Verdict {
    let reason = short_reason(err);
    match err {
        Error::TooManyConnections { .. } => Verdict::TooManyConnections {
            wait: PENALTY_LONG,
            reason,
        },
        Error::TooManyIps { .. } => Verdict::Block {
            wait: PENALTY_LONG,
            reason,
        },
        Error::Rejected { code, message }
        | Error::Auth(AuthError::AccessDenied { code, message })
        | Error::Auth(AuthError::Unexpected { code, message }) => Verdict::Block {
            wait: by_code(*code, message),
            reason,
        },
        // 481/482: credentials refused.
        Error::Auth(AuthError::Rejected { .. }) => Verdict::Block {
            wait: PENALTY_LONG,
            reason,
        },
        _ => Verdict::Transient,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::needless_pass_by_value)]
    fn wait(v: Verdict) -> Duration {
        match v {
            Verdict::Block { wait, .. } | Verdict::TooManyConnections { wait, .. } => wait,
            Verdict::Transient => panic!("transient"),
        }
    }

    fn rejected(code: u16, message: &str) -> Error {
        Error::Rejected {
            code,
            message: message.into(),
        }
    }

    #[test]
    fn matrix() {
        assert_eq!(wait(classify(&rejected(502, "bad username"))), PENALTY_LONG);
        assert_eq!(wait(classify(&rejected(502, "no way"))), PENALTY_502);
        assert_eq!(
            wait(classify(&rejected(502, "Account expired"))),
            PENALTY_LONG
        );
        assert_eq!(wait(classify(&rejected(400, ""))), VERY_SHORT);
        assert_eq!(wait(classify(&rejected(500, "what"))), UNKNOWN);
        assert_eq!(wait(classify(&rejected(500, "invalid"))), PENALTY_LONG);
        let auth = |code, m: &str| {
            Error::Auth(AuthError::Unexpected {
                code,
                message: m.into(),
            })
        };
        assert_eq!(wait(classify(&auth(452, "x"))), PENALTY_LONG);
        assert_eq!(wait(classify(&auth(999, "x"))), UNKNOWN);
        assert_eq!(
            wait(classify(&Error::Auth(AuthError::Rejected {
                code: 481,
                message: "x".into()
            }))),
            PENALTY_LONG
        );
        assert!(matches!(
            classify(&Error::TooManyConnections {
                code: 502,
                message: "x".into()
            }),
            Verdict::TooManyConnections { wait, .. } if wait == PENALTY_LONG
        ));
        assert_eq!(classify(&Error::Timeout), Verdict::Transient);
    }

    #[test]
    fn reasons_are_terse() {
        let e = Error::TooManyConnections {
            code: 481,
            message: "too many connections ".into(),
        };
        assert_eq!(short_reason(&e), "481 too many connections");
        let e = Error::Auth(AuthError::Rejected {
            code: 481,
            message: String::new(),
        });
        assert_eq!(short_reason(&e), "481");
    }
}
