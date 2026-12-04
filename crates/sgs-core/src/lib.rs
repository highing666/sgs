use serde::{Deserialize, Serialize};

pub const SEAT_COUNT: u8 = 8;
pub const PROTOCOL_VERSION: u32 = 1;

/// Fixed physical seat on the 8-player table (`0..8`, Lord starts at `0`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct Seat(pub u8);

impl Seat {
    pub fn new(index: u8) -> Option<Self> {
        (index < SEAT_COUNT).then_some(Self(index))
    }

    pub fn index(self) -> usize {
        usize::from(self.0)
    }
}

/// Hidden role (except Lord) defining win condition in an 8-player Identity match.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum Role {
    Lord,
    Loyalist,
    Rebel,
    Renegade,
}

/// Semantic atomic action submitted in response to a `Prompt`.
/// Expanded in M1 with full 8-player Junzheng actions.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum Action {
    Pass,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seat_validates_eight_player_bounds() {
        assert_eq!(Seat::new(0), Some(Seat(0)));
        assert_eq!(Seat::new(7), Some(Seat(7)));
        assert_eq!(Seat::new(8), None);
    }
}
