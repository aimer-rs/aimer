use std::collections::BTreeMap;

use super::{
    AssetRef, AssetSource, Icon, IconContext, IconDirection, IconSource, IconTheme, IconTint,
};

#[test]
fn source_identity_is_stable_and_includes_network_request_variants() {
    let mut uppercase = BTreeMap::new();
    uppercase.insert("Accept".to_owned(), "image/avif".to_owned());
    let mut lowercase = BTreeMap::new();
    lowercase.insert("accept".to_owned(), "image/avif".to_owned());

    let first = AssetRef::new(AssetSource::network(
        "https://cdn.example/icon.svg",
        uppercase,
    ))
    .unwrap();
    let second = AssetRef::new(AssetSource::network(
        "https://cdn.example/icon.svg",
        lowercase,
    ))
    .unwrap();
    assert_eq!(first.id(), second.id());

    let changed = AssetRef::new(AssetSource::network(
        "https://cdn.example/icon.svg",
        BTreeMap::from([("accept".to_owned(), "image/png".to_owned())]),
    ))
    .unwrap();
    assert_ne!(first.id(), changed.id());
}

#[test]
fn icon_resolution_applies_theme_rtl_size_tint_and_high_contrast() {
    let light = IconSource::glyph("Symbols", 'L');
    let dark = IconSource::glyph("Symbols", 'D');
    let source = IconSource::themed(
        IconSource::directional(light.clone(), IconSource::glyph("Symbols", 'R')),
        dark.clone(),
    );
    let icon = Icon::new(source)
        .size(28.0)
        .unwrap()
        .tint(IconTint::rgba(1, 2, 3, 4))
        .high_contrast_tint(IconTint::rgba(9, 8, 7, 6));

    let resolved = icon.resolve(IconContext::new(IconTheme::Light, IconDirection::Rtl, true));
    assert_eq!(resolved.source(), &IconSource::glyph("Symbols", 'R'));
    assert_eq!(resolved.size(), 28.0);
    assert_eq!(resolved.tint(), Some(IconTint::rgba(9, 8, 7, 6)));

    let resolved = icon.resolve(IconContext::new(IconTheme::Dark, IconDirection::Ltr, false));
    assert_eq!(resolved.source(), &dark);
    assert_eq!(resolved.tint(), Some(IconTint::rgba(1, 2, 3, 4)));
}
