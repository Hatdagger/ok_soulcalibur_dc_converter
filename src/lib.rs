//! Soulcalibur (Dreamcast, USA T-1401N) data, read from your own disc for OpenKumite: the `.DAT` archives, their
//! compression, fighter models and textures. See `format-notes` in the README.

pub mod ending;
pub mod fighters;
#[cfg(feature = "cli")]
pub mod gltf;
pub mod model;
pub mod motion;
pub mod moves;
pub mod nlz;
pub mod olnk;
pub mod reach;
pub mod stage;
pub mod texture;
