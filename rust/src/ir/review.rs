use std::{error::Error, fmt};

use super::{IrError, IrFavoriteUpdate};

const MAX_COMMENT_LENGTH: usize = 4096;

/// Partial update to the authenticated player's review of a chart.
///
/// `None` leaves a field unchanged. Zero level and empty comment clear their fields.
/// Favorite selects or removes one reaction, independently of local bookmarks and visibility.
/// LN mode is the score bucket (0=LN, 1=CN, 2=HCN); `None` means unspecified.
#[derive(Debug, Clone, PartialEq)]
pub struct IrReview {
    sha256: String,
    level: Option<f64>,
    comment: Option<String>,
    favorite: Option<IrFavoriteUpdate>,
    ln_mode: Option<i32>,
}

impl IrReview {
    pub fn new(
        sha256: &str,
        level: Option<f64>,
        comment: Option<String>,
        favorite: Option<IrFavoriteUpdate>,
        ln_mode: Option<i32>,
    ) -> Result<Self, InvalidReview> {
        if !is_sha256(sha256) {
            return Err(InvalidReview::Sha256);
        }
        if level.is_some_and(|level| !level.is_finite() || level < 0.0) {
            return Err(InvalidReview::Level);
        }
        // Counted in UTF-16 units, like Java's String.length()
        let too_long = |comment: &str| comment.encode_utf16().count() > MAX_COMMENT_LENGTH;
        if comment.as_deref().is_some_and(too_long) {
            return Err(InvalidReview::CommentTooLong);
        }
        if ln_mode.is_some_and(|mode| !is_ln_mode(mode)) {
            return Err(InvalidReview::LnMode);
        }
        if favorite.is_some() && (ln_mode.is_none() || level.is_some() || comment.is_some()) {
            return Err(InvalidReview::MixedFavorite);
        }
        if level.is_none() && comment.is_none() && favorite.is_none() {
            return Err(InvalidReview::Empty);
        }
        Ok(Self {
            sha256: sha256.to_ascii_lowercase(),
            level,
            comment,
            favorite,
            ln_mode,
        })
    }

    /// The answer of an IR that does not take reviews
    pub fn unsupported() -> IrError {
        IrError::Unsupported("Review updates not supported".into())
    }

    /// In lower case
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    pub fn level(&self) -> Option<f64> {
        self.level
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }

    pub fn favorite(&self) -> Option<IrFavoriteUpdate> {
        self.favorite
    }

    pub fn ln_mode(&self) -> Option<i32> {
        self.ln_mode
    }
}

/// Confirmed server state; a failed/unavailable lookup must never be represented by favorite=0.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IrReviewState {
    sha256: String,
    ln_mode: i32,
    favorite: u8,
}

impl IrReviewState {
    pub fn new(sha256: &str, ln_mode: i32, favorite: i32) -> Result<Self, InvalidReview> {
        Ok(Self {
            sha256: validate_chart(sha256, ln_mode)?,
            ln_mode,
            favorite: u8::try_from(favorite).map_err(|_| InvalidReview::FavoriteState)?,
        })
    }

    /// The answer of an IR that cannot look up reviews
    pub fn unsupported() -> IrError {
        IrError::Unsupported("Review lookup not supported".into())
    }

    /// In lower case
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    pub fn ln_mode(&self) -> i32 {
        self.ln_mode
    }

    /// The selected reactions, as [`IrFavoriteUpdate`] flags
    pub fn favorite(&self) -> i32 {
        self.favorite.into()
    }
}

/// The hash in lower case, if a review of this chart can exist
pub(super) fn validate_chart(sha256: &str, ln_mode: i32) -> Result<String, InvalidReview> {
    if is_sha256(sha256) && is_ln_mode(ln_mode) {
        Ok(sha256.to_ascii_lowercase())
    } else {
        Err(InvalidReview::Chart)
    }
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_ln_mode(mode: i32) -> bool {
    (0..=2).contains(&mode)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidReview {
    /// The chart or the LN mode of an [`IrReviewState`]
    Chart,
    Sha256,
    Level,
    CommentTooLong,
    LnMode,
    MixedFavorite,
    Empty,
    FavoriteState,
}

impl fmt::Display for InvalidReview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Chart => "Invalid review chart or LN mode",
            Self::Sha256 => "Invalid review chart SHA-256",
            Self::Level => "Invalid review level",
            Self::CommentTooLong => "Review comment too long",
            Self::LnMode => "Invalid review LN mode",
            Self::MixedFavorite => {
                "Favorite updates require an LN mode and cannot mix review fields"
            }
            Self::Empty => "Review update has no fields",
            Self::FavoriteState => "Invalid favorite state",
        })
    }
}

impl Error for InvalidReview {}

impl From<InvalidReview> for IrError {
    fn from(error: InvalidReview) -> Self {
        Self::Failed(error.to_string())
    }
}

/// The validation part of `IRFavoriteTest.java`
#[cfg(test)]
mod tests {
    use super::*;

    fn hash() -> String {
        "aB".repeat(32)
    }

    #[test]
    fn favorite_updates_stand_alone() {
        let favorite = Some(IrFavoriteUpdate::new(1, true).unwrap());
        let new = |level, comment, mode| IrReview::new(&hash(), level, comment, favorite, mode);
        assert_eq!(new(None, None, None), Err(InvalidReview::MixedFavorite));
        assert_eq!(
            new(Some(12.0), None, Some(0)),
            Err(InvalidReview::MixedFavorite)
        );
        let comment = Some("comment".into());
        assert_eq!(
            new(None, comment, Some(0)),
            Err(InvalidReview::MixedFavorite)
        );
        let review = new(None, None, Some(2)).unwrap();
        assert_eq!(review.sha256(), hash().to_lowercase());
        assert_eq!((review.favorite(), review.ln_mode()), (favorite, Some(2)));
    }

    #[test]
    fn comment_length_is_in_utf16_units() {
        let new = |comment: String| IrReview::new(&hash(), None, Some(comment), None, None);
        assert!(new("あ".repeat(4096)).is_ok());
        assert!(new("🎵".repeat(2048)).is_ok());
        assert_eq!(new("🎵".repeat(2049)), Err(InvalidReview::CommentTooLong));
    }

    #[test]
    fn state_is_validated() {
        assert_eq!(IrReviewState::new(&hash(), 3, 0), Err(InvalidReview::Chart));
        assert_eq!(IrReviewState::new("bad", 0, 0), Err(InvalidReview::Chart));
        assert_eq!(
            IrReviewState::new(&hash(), 0, 256),
            Err(InvalidReview::FavoriteState)
        );
    }
}
