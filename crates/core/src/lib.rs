//! `lini-core` — the dependency-free vocabulary (positions, bias, offsets) shared across Lini.
//! See `AGENTS.md` for this crate's charter.

pub mod position;
pub use position::{Bias, ByteOffset, CharOffset, Point, Utf16Offset};

pub mod latency;
pub use latency::{DurationNanos, LatencyHistogram};

pub mod coldstart;
pub use coldstart::ColdStart;

pub mod style;
pub use style::StyleId;

pub mod decoration;
pub use decoration::DecorationId;
