mod asset_bytes;
mod asset_ref;
mod bundled;
mod icon;

#[cfg(not(target_arch = "wasm32"))]
pub use asset_bytes::read_asset_bytes;
#[cfg(target_arch = "wasm32")]
pub use asset_bytes::fetch_bytes;
pub use asset_ref::{AssetId, AssetIdError, AssetRef, AssetSource};
pub use bundled::{
    BundleAsset, BundleDocuments, BundleFont, BundleFontError, BundleImage, BundleOther, BundleSvg,
};
pub use icon::{
    Icon, IconContext, IconDirection, IconError, IconSource, IconTheme, IconTint, ResolvedIcon,
};

pub mod font {
    pub use aimer_cupid::font::*;
}

pub use aimer_svg::SvgAsset;
pub use font::{
    FontError, FontFamily, FontRegistration, FontRegistry, FontStyle, FontWeight,
    bundled_monospace_bytes,
};

#[cfg(test)]
mod public_api_tests {
    use aimer_widget::Widget;

    use super::{FontFamily, SvgAsset};

    #[test]
    fn exposes_font_and_svg_assets_from_one_crate() {
        assert_ne!(FontFamily::SANS_SERIF, FontFamily::MONOSPACE);
        assert_eq!(SvgAsset::new("assets/icon.svg").name(), "SvgAsset");
    }
}

#[cfg(test)]
mod w13_tests;
