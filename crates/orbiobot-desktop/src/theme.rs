#![allow(dead_code)]

//! Dashboard-matched colours and type sizes.
//!
//! Values follow the Orbiobot dashboard: zinc background, indigo brand,
//! Inter type, soft borders and 16px cards.

use gpui::Hsla;

pub const BG: Hsla = Hsla {
    h: 0.667,
    s: 0.07,
    l: 0.04,
    a: 1.0,
};
pub const SURFACE: Hsla = Hsla {
    h: 0.667,
    s: 0.06,
    l: 0.10,
    a: 1.0,
};
pub const SURFACE_SOFT: Hsla = Hsla {
    h: 0.667,
    s: 0.06,
    l: 0.10,
    a: 0.72,
};
pub const BORDER: Hsla = Hsla {
    h: 0.667,
    s: 0.04,
    l: 0.16,
    a: 1.0,
};
pub const BORDER_STRONG: Hsla = Hsla {
    h: 0.667,
    s: 0.04,
    l: 0.25,
    a: 1.0,
};
pub const TEXT: Hsla = Hsla {
    h: 0.667,
    s: 0.05,
    l: 0.96,
    a: 1.0,
};
pub const MUTED: Hsla = Hsla {
    h: 0.667,
    s: 0.04,
    l: 0.65,
    a: 1.0,
};
pub const MUTED_DIM: Hsla = Hsla {
    h: 0.667,
    s: 0.04,
    l: 0.45,
    a: 1.0,
};
pub const BRAND: Hsla = Hsla {
    h: 0.663,
    s: 0.84,
    l: 0.67,
    a: 1.0,
};
pub const BRAND_STRONG: Hsla = Hsla {
    h: 0.676,
    s: 0.76,
    l: 0.59,
    a: 1.0,
};
pub const BRAND_SOFT: Hsla = Hsla {
    h: 0.663,
    s: 0.84,
    l: 0.78,
    a: 1.0,
};
pub const WARNING: Hsla = Hsla {
    h: 0.11,
    s: 0.90,
    l: 0.56,
    a: 1.0,
};
pub const SUCCESS: Hsla = Hsla {
    h: 0.444,
    s: 0.64,
    l: 0.52,
    a: 1.0,
};
pub const WHITE: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 1.0,
    a: 1.0,
};

pub mod text {
    use gpui::{Pixels, px};

    pub const TITLE: Pixels = px(28.0);
    pub const HEADING: Pixels = px(20.0);
    pub const BODY: Pixels = px(14.0);
    pub const LABEL: Pixels = px(12.0);
    pub const SMALL: Pixels = px(11.0);
}
