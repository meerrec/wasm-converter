//! Unicode/glyph coverage поверх существующего `skrifa`, без JS-парсера метрик.
#![allow(dead_code)] // Внутренний A05 контур подключается к adapters в A07.

use skrifa::instance::{Location, Size};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId, MetadataProvider};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub(crate) enum CoverageError {
    #[error("invalid font data: {0}")]
    InvalidFont(String),
    #[error("font unitsPerEm is zero")]
    ZeroUnitsPerEm,
    #[error("code point U+{0:04X} is outside Unicode")]
    InvalidCodePoint(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GlyphCoverageKind {
    Mapped,
    MissingGlyph,
    ZeroWidth,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GlyphCoverage {
    pub(crate) code_point: u32,
    pub(crate) glyph_id: Option<u32>,
    pub(crate) advance_font_units: Option<f32>,
    pub(crate) kind: GlyphCoverageKind,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FontCoverage {
    pub(crate) units_per_em: u16,
    pub(crate) code_points: Vec<u32>,
    pub(crate) mapped_glyphs: u32,
    pub(crate) zero_width_code_points: Vec<u32>,
}

fn font(bytes: &[u8]) -> Result<FontRef<'_>, CoverageError> {
    FontRef::new(bytes).map_err(|error| CoverageError::InvalidFont(error.to_string()))
}

pub(crate) fn analyze_font(bytes: &[u8]) -> Result<FontCoverage, CoverageError> {
    let font = font(bytes)?;
    let units_per_em = font
        .head()
        .map_err(|error| CoverageError::InvalidFont(error.to_string()))?
        .units_per_em();
    if units_per_em == 0 {
        return Err(CoverageError::ZeroUnitsPerEm);
    }
    let charmap = font.charmap();
    let location = Location::default();
    let metrics = skrifa::metrics::GlyphMetrics::new(&font, Size::unscaled(), &location);
    let mut code_points = Vec::new();
    let mut zero_width_code_points = Vec::new();
    let mut mapped_glyphs = 0_u32;
    for (code_point, glyph) in charmap.mappings() {
        code_points.push(code_point);
        mapped_glyphs = mapped_glyphs.saturating_add(1);
        if metrics.advance_width(glyph) == Some(0.0) {
            zero_width_code_points.push(code_point);
        }
    }
    code_points.sort_unstable();
    code_points.dedup();
    zero_width_code_points.sort_unstable();
    zero_width_code_points.dedup();
    Ok(FontCoverage {
        units_per_em,
        code_points,
        mapped_glyphs,
        zero_width_code_points,
    })
}

pub(crate) fn probe_code_point(
    bytes: &[u8],
    code_point: u32,
) -> Result<GlyphCoverage, CoverageError> {
    if code_point > 0x10ffff {
        return Err(CoverageError::InvalidCodePoint(code_point));
    }
    let font = font(bytes)?;
    let charmap = font.charmap();
    let Some(glyph) = charmap.map(code_point) else {
        return Ok(GlyphCoverage {
            code_point,
            glyph_id: None,
            advance_font_units: None,
            kind: GlyphCoverageKind::MissingGlyph,
        });
    };
    if glyph == GlyphId::NOTDEF {
        return Ok(GlyphCoverage {
            code_point,
            glyph_id: Some(glyph.to_u32()),
            advance_font_units: None,
            kind: GlyphCoverageKind::MissingGlyph,
        });
    }
    let location = Location::default();
    let metrics = skrifa::metrics::GlyphMetrics::new(&font, Size::unscaled(), &location);
    let advance = metrics.advance_width(glyph);
    Ok(GlyphCoverage {
        code_point,
        glyph_id: Some(glyph.to_u32()),
        advance_font_units: advance,
        kind: if advance == Some(0.0) {
            GlyphCoverageKind::ZeroWidth
        } else {
            GlyphCoverageKind::Mapped
        },
    })
}

pub(crate) fn coverage_ranges(code_points: &[u32]) -> Result<Vec<(u32, u32)>, CoverageError> {
    let mut sorted = code_points.to_vec();
    for &code_point in &sorted {
        if code_point > 0x10ffff {
            return Err(CoverageError::InvalidCodePoint(code_point));
        }
    }
    sorted.sort_unstable();
    sorted.dedup();
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for code_point in sorted {
        if let Some((_, end)) = ranges.last_mut() {
            if code_point <= end.saturating_add(1) {
                *end = code_point;
                continue;
            }
        }
        ranges.push((code_point, code_point));
    }
    Ok(ranges)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARLITO: &[u8] = include_bytes!("fonts/carlito-subset.ttf");

    #[test]
    fn coverage_comes_from_cmap_and_contains_expected_scripts() {
        let coverage = analyze_font(CARLITO).expect("coverage");
        assert_eq!(coverage.units_per_em, 2048);
        assert!(coverage.mapped_glyphs > 400);
        assert!(coverage.code_points.contains(&u32::from('A')));
        assert!(coverage.code_points.contains(&0x0416));
        assert!(coverage.code_points.contains(&0x2116));
        assert!(!coverage.code_points.contains(&0x4e2d));
        assert!(coverage.zero_width_code_points.contains(&0x0483));
        let zero = probe_code_point(CARLITO, 0x0483).expect("zero-width probe");
        assert_eq!(zero.kind, GlyphCoverageKind::ZeroWidth);
        assert_eq!(zero.advance_font_units, Some(0.0));
    }

    #[test]
    fn missing_glyph_is_not_zero_width() {
        let missing = probe_code_point(CARLITO, 0x4e2d).expect("missing probe");
        assert_eq!(missing.kind, GlyphCoverageKind::MissingGlyph);
        assert_eq!(missing.glyph_id, None);
        assert_eq!(missing.advance_font_units, None);
        let ascii = probe_code_point(CARLITO, u32::from('A')).expect("ASCII probe");
        assert_eq!(ascii.kind, GlyphCoverageKind::Mapped);
        assert!(ascii.advance_font_units.is_some_and(|value| value > 0.0));
    }

    #[test]
    fn coverage_ranges_are_sorted_merged_and_bounded() {
        assert_eq!(
            coverage_ranges(&[0x41, 0x30, 0x42, 0x41, 0x44]).expect("ranges"),
            [(0x30, 0x30), (0x41, 0x42), (0x44, 0x44),]
        );
        assert!(coverage_ranges(&[0x110000]).is_err());
    }

    #[test]
    fn malformed_font_is_a_controlled_error() {
        assert!(matches!(
            analyze_font(&[0, 1, 2]),
            Err(CoverageError::InvalidFont(_))
        ));
    }
}
