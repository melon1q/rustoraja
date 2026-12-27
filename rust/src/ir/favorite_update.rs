use std::{error::Error, fmt};

/// One idempotent change to the authenticated player's six chart reactions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IrFavoriteUpdate {
    flag: i32,
    selected: bool,
}

impl IrFavoriteUpdate {
    pub const MUSIC: i32 = 1;
    pub const PLAYABILITY: i32 = 2;
    pub const VISUALS: i32 = 4;
    pub const IDEA: i32 = 8;
    pub const MOVED: i32 = 16;
    pub const REPLAY: i32 = 32;

    /// `flag` must be exactly one of the reaction constants.
    pub fn new(flag: i32, selected: bool) -> Result<Self, InvalidFavoriteFlag> {
        if flag <= 0 || flag > Self::REPLAY || flag.count_ones() != 1 {
            return Err(InvalidFavoriteFlag(flag));
        }
        Ok(Self { flag, selected })
    }

    pub fn flag(self) -> i32 {
        self.flag
    }

    pub fn selected(self) -> bool {
        self.selected
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidFavoriteFlag(pub i32);

impl fmt::Display for InvalidFavoriteFlag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Invalid favorite reaction flag: {}", self.0)
    }
}

impl Error for InvalidFavoriteFlag {}
