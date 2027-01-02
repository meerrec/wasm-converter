//! doc-converter-render — painter, DisplayList, SAB ring, геометрия и метрики текста.
//!
//! Фаза 2: OffscreenCanvas painter + двойная буферизация DisplayList.
//! Спринт 5.5: `font`, `text_measure`, `geometry`, `viewport` — общая граница
//! с `xlsx`/`docx` (ADR-0003); `canvas` — жизненный цикл OffscreenCanvas-
//! контекста (только wasm32).

pub mod chart;
pub mod display_list;
pub mod font;
mod font_contract;
mod font_coverage;
mod font_kernel;
mod font_resolver;
mod font_sha256;
pub mod geometry;
pub mod kern;
pub mod painter;
pub mod plugin;
pub mod sab;
pub mod text_measure;
pub mod viewport;

#[cfg(target_arch = "wasm32")]
pub mod canvas;

pub use display_list::{
    Color, DecodeError, DisplayList, DisplayListReader, DrawCommand, LineStyle, StringRef,
    TextAlign, TextBaseline,
};
