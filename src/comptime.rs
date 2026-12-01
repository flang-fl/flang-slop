//! Compile-time build planning and evaluation.

use std::fmt;

mod eval;

pub use eval::{BuildPlan, plan};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Pc,
    Df,
}

impl Target {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pc" => Some(Self::Pc),
            "df" => Some(Self::Df),
            _ => None,
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pc => formatter.write_str("pc"),
            Self::Df => formatter.write_str("df"),
        }
    }
}
