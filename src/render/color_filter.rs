// SPDX-FileCopyrightText: 2026 Daniel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Composed CSS colour filters.
//!
//! CSS colour filters are affine transforms of the straight-alpha RGB colour.
//! The compositor applies them in one shader pass, so the whole filter list is
//! composed into a single 3x3 matrix plus offset and an alpha multiplier. The
//! composition mirrors [`crate::css::properties::effects::apply_color_filters`]
//! exactly for the supported functions; spatial filters force the full Vello
//! path and are not approximated here.

use crate::css::properties::Filter;

/// `out = matrix * rgb + offset`, with `out.a = rgb.a * alpha`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorFilter {
    /// Row-major 3x3 RGB matrix.
    pub matrix: [f32; 9],
    pub offset: [f32; 3],
    pub alpha: f32,
}

impl Default for ColorFilter {
    fn default() -> Self {
        Self::identity()
    }
}

impl ColorFilter {
    pub const fn identity() -> Self {
        Self {
            matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            offset: [0.0; 3],
            alpha: 1.0,
        }
    }

    /// Compose a CSS filter list in order. Returns `None` when the list has a
    /// spatial filter (`blur()`/`drop-shadow()`), which needs an offscreen
    /// layer and must fall back instead of being approximated.
    pub fn from_filters(filters: &[Filter]) -> Option<Self> {
        let mut result = Self::identity();
        for filter in filters {
            let step = match filter {
                Filter::Brightness(amount) => Self::scale(*amount),
                Filter::Contrast(amount) => Self {
                    matrix: [*amount, 0.0, 0.0, 0.0, *amount, 0.0, 0.0, 0.0, *amount],
                    offset: [0.5 * (1.0 - amount); 3],
                    alpha: 1.0,
                },
                Filter::Saturate(amount) => {
                    // luma + (rgb - luma) * amount
                    let inverse = 1.0 - amount;
                    Self::no_offset([
                        amount + inverse * 0.2126,
                        inverse * 0.7152,
                        inverse * 0.0722,
                        inverse * 0.2126,
                        amount + inverse * 0.7152,
                        inverse * 0.0722,
                        inverse * 0.2126,
                        inverse * 0.7152,
                        amount + inverse * 0.0722,
                    ])
                }
                Filter::Grayscale(amount) => {
                    // rgb + (luma - rgb) * amount
                    let keep = 1.0 - amount;
                    Self::no_offset([
                        keep + amount * 0.2126,
                        amount * 0.7152,
                        amount * 0.0722,
                        amount * 0.2126,
                        keep + amount * 0.7152,
                        amount * 0.0722,
                        amount * 0.2126,
                        amount * 0.7152,
                        keep + amount * 0.0722,
                    ])
                }
                Filter::Sepia(amount) => {
                    // rgb + (sepia(rgb) - rgb) * amount
                    let keep = 1.0 - amount;
                    Self::no_offset([
                        keep + amount * 0.393,
                        amount * 0.769,
                        amount * 0.189,
                        amount * 0.349,
                        keep + amount * 0.686,
                        amount * 0.168,
                        amount * 0.272,
                        amount * 0.534,
                        keep + amount * 0.131,
                    ])
                }
                Filter::Invert(amount) => Self {
                    matrix: [
                        1.0 - 2.0 * amount,
                        0.0,
                        0.0,
                        0.0,
                        1.0 - 2.0 * amount,
                        0.0,
                        0.0,
                        0.0,
                        1.0 - 2.0 * amount,
                    ],
                    offset: [*amount; 3],
                    alpha: 1.0,
                },
                Filter::HueRotate(angle) => {
                    let (sin, cos) = angle.to_radians().sin_cos();
                    Self::no_offset([
                        0.213 + cos * 0.787 - sin * 0.213,
                        0.715 - cos * 0.715 - sin * 0.715,
                        0.072 - cos * 0.072 + sin * 0.928,
                        0.213 - cos * 0.213 + sin * 0.143,
                        0.715 + cos * 0.285 + sin * 0.140,
                        0.072 - cos * 0.072 - sin * 0.283,
                        0.213 - cos * 0.213 - sin * 0.787,
                        0.715 - cos * 0.715 + sin * 0.715,
                        0.072 + cos * 0.928 + sin * 0.072,
                    ])
                }
                Filter::Opacity(amount) => Self {
                    alpha: *amount,
                    ..Self::identity()
                },
                Filter::Blur(_) | Filter::DropShadow(_) => return None,
            };
            result = result.then(&step);
        }
        Some(result)
    }

    fn scale(amount: f32) -> Self {
        Self {
            matrix: [amount, 0.0, 0.0, 0.0, amount, 0.0, 0.0, 0.0, amount],
            ..Self::identity()
        }
    }

    fn no_offset(matrix: [f32; 9]) -> Self {
        Self {
            matrix,
            offset: [0.0; 3],
            alpha: 1.0,
        }
    }

    /// Apply `self` first and `next` second.
    fn then(&self, next: &Self) -> Self {
        let mut matrix = [0.0; 9];
        for row in 0..3 {
            for column in 0..3 {
                matrix[row * 3 + column] = (0..3)
                    .map(|index| next.matrix[row * 3 + index] * self.matrix[index * 3 + column])
                    .sum();
            }
        }
        let mut offset = [0.0; 3];
        for row in 0..3 {
            offset[row] = (0..3)
                .map(|index| next.matrix[row * 3 + index] * self.offset[index])
                .sum::<f32>()
                + next.offset[row];
        }
        Self {
            matrix,
            offset,
            alpha: self.alpha * next.alpha,
        }
    }

    /// Apply the composed filter to a straight-alpha colour.
    pub fn apply_rgba(&self, color: [f32; 4]) -> [f32; 4] {
        let rgb = [color[0], color[1], color[2]];
        let mut out = [0.0; 3];
        for row in 0..3 {
            out[row] = (0..3)
                .map(|index| self.matrix[row * 3 + index] * rgb[index])
                .sum::<f32>()
                + self.offset[row];
            out[row] = out[row].clamp(0.0, 1.0);
        }
        [
            out[0],
            out[1],
            out[2],
            (color[3] * self.alpha).clamp(0.0, 1.0),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::ColorFilter;
    use crate::css::properties::Filter;
    use crate::css::values::Angle;
    use vello::peniko::Color;

    const COLORS: [[f32; 4]; 6] = [
        [0.0, 0.0, 0.0, 1.0],
        [1.0, 1.0, 1.0, 1.0],
        [0.2, 0.5, 0.9, 1.0],
        [0.93, 0.11, 0.47, 0.6],
        [0.35, 0.35, 0.35, 1.0],
        [0.05, 0.72, 0.31, 0.25],
    ];

    fn assert_matches(filters: &[Filter]) {
        let composed = ColorFilter::from_filters(filters).expect("colour-only filter list");
        for color in COLORS {
            let expected =
                crate::css::properties::effects::apply_color_filters(Color::new(color), filters)
                    .components;
            let actual = composed.apply_rgba(color);
            for channel in 0..4 {
                assert!(
                    (actual[channel] - expected[channel]).abs() < 1e-4,
                    "channel {channel} differs for {filters:?}: {actual:?} vs {expected:?}"
                );
            }
        }
    }

    #[test]
    fn brightness_saturate_sepia_matches_cpu_filters() {
        assert_matches(&[
            Filter::Brightness(0.72),
            Filter::Saturate(0.85),
            Filter::Sepia(0.3),
        ]);
    }

    #[test]
    fn contrast_invert_matches_cpu_filters() {
        assert_matches(&[Filter::Contrast(1.4), Filter::Invert(0.25)]);
    }

    #[test]
    fn hue_rotate_matches_cpu_filters() {
        assert_matches(&[Filter::HueRotate(Angle(135.0))]);
        assert_matches(&[
            Filter::HueRotate(Angle(-40.0)),
            Filter::Grayscale(0.5),
            Filter::Brightness(1.1),
        ]);
    }

    #[test]
    fn opacity_and_long_chain_match_cpu_filters() {
        assert_matches(&[
            Filter::Brightness(1.2),
            Filter::Contrast(0.8),
            Filter::Saturate(1.3),
            Filter::Opacity(0.45),
        ]);
    }

    #[test]
    fn spatial_filters_are_not_approximated() {
        assert!(ColorFilter::from_filters(&[Filter::Brightness(0.5)]).is_some());
        assert!(
            ColorFilter::from_filters(&[
                Filter::Brightness(0.5),
                Filter::Blur(crate::css::values::Length::Px(4.0)),
            ])
            .is_none()
        );
    }
}
