mod asset_bytes;
mod asset_ref;
mod bundled;
mod icon;

#[cfg(not(target_arch = "wasm32"))]
pub use asset_bytes::read_asset_bytes;
#[cfg(target_arch = "wasm32")]
pub use asset_bytes::fetch_bytes;
pub use asset_ref::{AssetId, AssetIdError, AssetRef, AssetSource};
#[cfg(feature = "svg")]
pub use bundled::BundleSvg;
pub use bundled::{BundleAsset, BundleDocuments, BundleFont, BundleFontError, BundleImage, BundleOther};
pub use icon::{
    Icon, IconContext, IconDirection, IconError, IconSource, IconTheme, IconTint, ResolvedIcon,
};

pub mod font {
    pub use aimer_cupid::font::*;
}

#[cfg(feature = "svg")]
pub use aimer_svg::SvgAsset;
pub use font::{
    FontError, FontFamily, FontRegistration, FontRegistry, FontStyle, FontWeight,
    bundled_monospace_bytes,
};

#[cfg(test)]
mod public_api_tests {
    use super::FontFamily;

    #[test]
    fn exposes_font_assets() {
        assert_ne!(FontFamily::SANS_SERIF, FontFamily::MONOSPACE);
    }

    #[cfg(feature = "svg")]
    #[test]
    fn exposes_svg_assets_from_the_same_crate() {
        use aimer_widget::Widget;

        assert_eq!(super::SvgAsset::new("assets/icon.svg").name(), "SvgAsset");
    }
}

#[cfg(test)]
mod w13_tests;
