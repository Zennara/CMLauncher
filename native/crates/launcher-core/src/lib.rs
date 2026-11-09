//! Installation storage and launch planning shared by desktop and controller UI.
mod catalog;
mod launch;
mod steam;
mod store;

pub use catalog::*;
pub use launch::*;
pub use steam::*;
pub use store::*;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Game {
    Cmz,
    Cmw,
}

impl Game {
    pub const ALL: [Self; 2] = [Self::Cmz, Self::Cmw];
    pub fn title(self) -> &'static str {
        match self {
            Self::Cmz => "CastleMiner Z",
            Self::Cmw => "CastleMiner Warfare",
        }
    }
    pub fn folder(self) -> &'static str {
        match self {
            Self::Cmz => "cmz",
            Self::Cmw => "cmw",
        }
    }
    pub fn app_id(self) -> u32 {
        match self {
            Self::Cmz => 253430,
            Self::Cmw => 675210,
        }
    }
    pub fn depot_id(self) -> u32 {
        self.app_id() + 1
    }
    pub fn executable(self) -> &'static str {
        match self {
            Self::Cmz => "CastleMinerZ.exe",
            Self::Cmw => "CastleMinerWarfare.exe",
        }
    }
}

#[cfg(test)]
mod tests;
