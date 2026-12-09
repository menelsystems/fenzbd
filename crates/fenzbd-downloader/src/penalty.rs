//! Login-failure classification: how long a refusing server is left alone (spec section 4.4).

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

/// How long a server stays blocked, by the kind of refusal.
const UNKNOWN: Duration = minutes(3.0);
const PENALTY_502: Duration = minutes(5.0);
const PENALTY_LONG: Duration = minutes(10.0);
const VERY_SHORT: Duration = minutes(0.1);

/// Why a server refused a connection or login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    /// Credentials refused (by code, or a 500/502 whose text mentions them).
    Credentials,
    /// A 502 about the account itself: payment, expiry, quota.
    Account,
    /// Any other 502 ("service unavailable").
    Unavailable,
    /// 400: the server is going away; try again almost at once.
    GoingAway,
    /// Anything else.
    Other,
}

impl Refusal {
    fn of(code: u16, msg: &str) -> Self {
        const CREDENTIAL_WORDS: &[&str] =
            &["username", "password", "invalid", "authen", "access denied"];
        const ACCOUNT_WORDS: &[&str] = &["credits", "paym", "expired", "exceeded", "quota"];
        let lower = msg.to_ascii_lowercase();
        let says = |words: &[&str]| words.iter().any(|w| lower.contains(w));
        match code {
            381 | 452 | 481 | 482 => Self::Credentials,
            500 | 502 if says(CREDENTIAL_WORDS) => Self::Credentials,
            502 if says(ACCOUNT_WORDS) => Self::Account,
            502 => Self::Unavailable,
            400 => Self::GoingAway,
            _ => Self::Other,
        }
    }

    fn penalty(self) -> Duration {
        match self {
            Self::Credentials | Self::Account => PENALTY_LONG,
            Self::Unavailable => PENALTY_502,
            Self::GoingAway => VERY_SHORT,
            Self::Other => UNKNOWN,
        }
    }
}

/// Penalty for a negative reply with `code` and `msg`.
fn by_code(code: u16, msg: &str) -> Duration {
    Refusal::of(code, msg).penalty()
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
        assert_eq!(
            wait(classify(&rejected(502, "Wrong PASSWORD"))),
            PENALTY_LONG
        );
        assert_eq!(wait(classify(&rejected(502, "try later"))), PENALTY_502);
        assert_eq!(
            wait(classify(&rejected(502, "Subscription payment overdue"))),
            PENALTY_LONG
        );
        assert_eq!(wait(classify(&rejected(400, "bye"))), VERY_SHORT);
        assert_eq!(wait(classify(&rejected(500, "huh"))), UNKNOWN);
        assert_eq!(
            wait(classify(&rejected(500, "authentication required"))),
            PENALTY_LONG
        );
        assert_eq!(wait(classify(&rejected(503, "invalid"))), UNKNOWN);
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
