pub mod chart;
pub mod clear;
pub mod course;
pub mod freq;
pub mod ids;
pub mod input;
pub mod judge;
pub mod lane;
pub mod latency;
pub mod replay;
pub mod score;
#[cfg(target_os = "macos")]
pub mod suspend;
#[cfg(target_os = "linux")]
#[path = "suspend_linux.rs"]
pub mod suspend;
pub mod time;

/// The name and version this player shows (window title, result screen text, Discord), apart from the
/// upstream BMZ version the crates carry.
pub const MELODIA_BMZ_DISPLAY: &str = "Melodia-BMZ 0.1.0";
