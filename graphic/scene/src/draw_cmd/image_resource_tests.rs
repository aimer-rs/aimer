use super::ImageResource;

#[test]
fn the_same_pixels_always_get_the_same_texture_id_and_revision() {
    let rgba = vec![7_u8; 2 * 3 * 4];
    assert_eq!(
        ImageResource::texture_id_for(&rgba, 2, 3),
        ImageResource::texture_id_for(&rgba.clone(), 2, 3)
    );
    assert_eq!(
        ImageResource::content_revision_for(&rgba, 2, 3),
        ImageResource::content_revision_for(&rgba.clone(), 2, 3)
    );
}

#[test]
fn the_size_is_part_of_the_identity() {
    let rgba = vec![7_u8; 2 * 3 * 4];
    assert_ne!(
        ImageResource::texture_id_for(&rgba, 2, 3),
        ImageResource::texture_id_for(&rgba, 3, 2)
    );
}

/// Two icons drawn at one size often share a plain edge, and one would show the pixels of the other.
#[test]
fn images_that_differ_only_in_the_middle_have_different_identities() {
    let width = 64;
    let mut rgba = vec![0_u8; width * width * 4];
    let id = ImageResource::texture_id_for(&rgba, width as u32, width as u32);
    let revision = ImageResource::content_revision_for(&rgba, width as u32, width as u32);
    let middle = rgba.len() / 2;
    rgba[middle] = 255;

    assert_ne!(ImageResource::texture_id_for(&rgba, width as u32, width as u32), id);
    assert_ne!(
        ImageResource::content_revision_for(&rgba, width as u32, width as u32),
        revision
    );
}

#[test]
fn the_identity_is_the_texture_id_and_the_revision() {
    let rgba = (0..2 * 3 * 4).map(|byte| byte as u8).collect::<Vec<u8>>();
    assert_eq!(
        ImageResource::identity_for(&rgba, 2, 3),
        (
            ImageResource::texture_id_for(&rgba, 2, 3),
            ImageResource::content_revision_for(&rgba, 2, 3)
        )
    );
}
