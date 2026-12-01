//! Material Liquid Glass para Windows.
//!
//! - [`lens`]: la óptica (mapas de refracción y brillo), Rust puro y probado con tests;
//! - [`capture`]: la pantalla en vivo detrás del vidrio (Windows.Graphics.Capture);
//! - [`material`]: la cadena de efectos de Direct2D que dibuja una pieza de vidrio;
//! - [`gpu`]: dispositivos Direct3D 11 / Direct2D compartidos;
//! - [`snapshot`]: guardar lo dibujado como PNG.

pub mod backdrop;
pub mod capture;
pub mod detect;
mod fx;
pub mod gpu;
pub mod lens;
pub mod material;
pub mod snapshot;
pub mod surface;

pub use material::{GlassRenderer, GlassStyle};
