//! Local pipe protocol. After READY, each request is a fixed-size pair of
//! normalized planar f32 channels; its reply is six planar mono f32 sources.
//! Both processes use native byte order. No audio is written to disk.

pub const READY: &[u8; 4] = b"GS01";
pub const RATE: usize = 44_100;
pub const SEGMENT: usize = RATE * 39 / 5;
pub const SOURCES: usize = 6;
