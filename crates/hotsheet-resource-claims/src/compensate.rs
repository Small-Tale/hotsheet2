//! HS2-Q9HWQC: an acquire whose outcome is unknown must not orphan a claim.
//!
//! A remote backend mints the renewal token before it asks the backend. When the answer
//! is lost (a timeout, a dropped connection, a stopped plugin) or Hot Sheet refuses the
//! grant it was given, the backend may hold a live claim whose token nobody received, and
//! the resource would stay blocked for the whole lease. The token never left this
//! process, so the acquire releases with it before it reports the failure, as the server
//! releases a parked grant whose client disconnected (`docs/36` §36.10).

use crate::error::ClaimError;

/// What the compensating release found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Withdrawal {
    /// The backend held this acquire's claim, and it has been released.
    Released,
    /// The backend holds no claim of this acquire: nothing changed.
    NoneHeld,
    /// The release could not be confirmed either way.
    Unknown,
}

impl Withdrawal {
    /// Read a token release's outcome. `expired` still cleared the slot; `token_invalid`
    /// and `not_holder` mean no claim of this token is there.
    pub(crate) fn of<T>(release: &Result<T, ClaimError>) -> Self {
        match release {
            Ok(_) | Err(ClaimError::Expired) => Self::Released,
            Err(ClaimError::TokenInvalid | ClaimError::NotHolder) => Self::NoneHeld,
            Err(_) => Self::Unknown,
        }
    }

    /// The acquire's own error, keeping its code, with what the compensation found.
    pub(crate) fn report(self, error: ClaimError) -> ClaimError {
        let note = match self {
            Self::Released => {
                "; the claim it took anyway was released, so the resource is not held by it"
            }
            Self::NoneHeld => return error,
            Self::Unknown => {
                "; it may have taken a claim whose token nobody received, which lapses at the end of its lease"
            }
        };
        match error {
            ClaimError::BackendUnreachable(message) => {
                ClaimError::BackendUnreachable(format!("{message}{note}"))
            }
            ClaimError::Invalid(message) => ClaimError::Invalid(format!("{message}{note}")),
            ClaimError::Storage(io) => {
                ClaimError::Storage(std::io::Error::other(format!("{io}{note}")))
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_q9hwqc_a_release_outcome_names_what_was_withdrawn() {
        let released: Result<(), ClaimError> = Ok(());
        assert_eq!(Withdrawal::of(&released), Withdrawal::Released);
        assert_eq!(
            Withdrawal::of::<()>(&Err(ClaimError::Expired)),
            Withdrawal::Released
        );
        for none in [ClaimError::TokenInvalid, ClaimError::NotHolder] {
            assert_eq!(Withdrawal::of::<()>(&Err(none)), Withdrawal::NoneHeld);
        }
        assert_eq!(
            Withdrawal::of::<()>(&Err(ClaimError::BackendUnreachable("down".into()))),
            Withdrawal::Unknown
        );
        let reported =
            Withdrawal::Released.report(ClaimError::BackendUnreachable("lost reply".into()));
        assert_eq!(reported.code(), "backend_unreachable");
        assert!(reported.to_string().contains("was released"), "{reported}");
        let unknown = Withdrawal::Unknown.report(ClaimError::Invalid("bad claim".into()));
        assert_eq!(unknown.code(), "invalid");
        assert!(unknown.to_string().contains("lapses"), "{unknown}");
        let storage = Withdrawal::Released.report(ClaimError::Storage(std::io::Error::other(
            "reply cut short",
        )));
        assert_eq!(storage.code(), "storage");
        assert!(storage.to_string().contains("was released"), "{storage}");
        let unchanged = Withdrawal::NoneHeld.report(ClaimError::BackendUnreachable("x".into()));
        assert_eq!(
            unchanged.to_string(),
            ClaimError::BackendUnreachable("x".into()).to_string()
        );
        assert!(matches!(
            Withdrawal::Unknown.report(ClaimError::Corrupt),
            ClaimError::Corrupt
        ));
    }
}
