//! Khmer shaping, in the order the OpenType Khmer specification gives.
//!
//! A syllable is a base with the signs written around it. What is written before the base on the
//! page follows it in the text, so a run is prepared a syllable at a time: a vowel drawn on both
//! sides is split into its two parts, and the left part and the leg of RO move to the front. The
//! font's lookups then run in two stages, each in the order the font lists them and not feature
//! by feature: a font relies on that order to choose a leg before it joins the base to a vowel.

use super::super::{SfntError, SfntFace};
use super::indic::{apply_alternate_lookup, apply_ligature_lookup, apply_multiple_lookup, apply_single_lookup};
use super::southeast_asian::{SoutheastAsianScript, is_khmer_base_start, is_script_codepoint, single_position_adjustment};
use super::{
    AimerShapedRun, DIST_TAG, GPOS_TAG, Gdef, KERN_TAG, KHMR_TAG, LayoutGlyph, LayoutScratch, LayoutState,
    LayoutTableState, LookupState, apply_gpos, context, mark_to_base_adjustment_for_lookup,
    mark_to_mark_adjustment_for_lookup, slice_from,
};

const COENG: char = '\u{17d2}';
const RO: char = '\u{179a}';
const VOWEL_E: char = '\u{17c1}';
/// GDEF's class for a glyph that combines with another.
const MARK_CLASS: u16 = 3;

type Item = (char, LayoutGlyph);

pub(super) fn shape_run(
    face: &SfntFace<'_>,
    layout: &LayoutState,
    text: &str,
    scratch: &mut LayoutScratch,
) -> Result<Option<AimerShapedRun>, SfntError> {
    let metrics = face.metrics()?;
    let advances = face.glyph_advances_with_metrics(metrics)?;
    scratch.items.clear();
    for (cluster, codepoint) in text.char_indices() {
        if codepoint == '\u{200b}' {
            // Kept, without a width, so that the text it stands for still has a place.
            let Some(glyph_id) = face.glyph_index(' ' as u32)? else {
                return Ok(None);
            };
            scratch.items.push((codepoint, LayoutGlyph::from_glyph_id(glyph_id, cluster, 0)));
            continue;
        }
        let left_part = is_two_sided_vowel(codepoint).then_some(VOWEL_E);
        for part in left_part.into_iter().chain([codepoint]) {
            let Some(glyph_id) = face.glyph_index(part as u32)? else {
                return Ok(None);
            };
            let Some(advance) = advances.get(usize::from(glyph_id)).copied() else {
                return Ok(None);
            };
            scratch.items.push((part, LayoutGlyph::from_glyph_id(glyph_id, cluster, advance)));
        }
    }
    reorder_syllables(&mut scratch.items);
    scratch.glyphs.clear();
    scratch.glyphs.extend(scratch.items.drain(..).map(|(_, glyph)| glyph));

    let glyphs = &mut scratch.glyphs;
    let mut supported = false;
    if let Some(gsub) = layout.gsub.as_ref() {
        for index in gsub.khmer_lookups.iter().flatten() {
            supported = true;
            let lookup = gsub.lookup(*index)?;
            match lookup.execution_type {
                1 => {
                    apply_single_lookup(face, metrics, advances, glyphs, &layout.gdef, gsub, lookup)?;
                }
                2 => {
                    apply_multiple_lookup(face, advances, glyphs, gsub, lookup)?;
                }
                3 => {
                    apply_alternate_lookup(face, metrics, glyphs, &layout.gdef, gsub, lookup)?;
                }
                4 => {
                    apply_ligature_lookup(face, metrics, advances, glyphs, &layout.gdef, gsub, lookup)?;
                }
                5 | 6 => {
                    context::apply_contextual_lookup(
                        face,
                        metrics,
                        glyphs,
                        &layout.gdef,
                        gsub,
                        lookup,
                        &mut scratch.context_candidates,
                    )?;
                }
                _ => return Ok(None),
            }
        }
    }
    if let Some(gpos) = layout.gpos.as_ref() {
        supported |= !gpos.khmer_lookups[0].is_empty();
        position(face, glyphs, &layout.gdef, gpos)?;
    }
    if !supported {
        return Ok(None);
    }
    Ok(Some(AimerShapedRun {
        units_per_em: metrics.units_per_em,
        glyphs: std::mem::take(glyphs),
    }))
}

/// Whether `codepoint` is a vowel drawn on both sides of its base: the sign E on the left, and a
/// right part for which the font has a form of the vowel's own glyph.
#[inline]
fn is_two_sided_vowel(codepoint: char) -> bool {
    matches!(codepoint, '\u{17be}'..='\u{17c0}' | '\u{17c4}' | '\u{17c5}')
}

/// Whether `codepoint` is a vowel drawn only to the left of its base.
#[inline]
fn is_left_vowel(codepoint: char) -> bool {
    matches!(codepoint, '\u{17c1}'..='\u{17c3}')
}

/// Puts every syllable in the order it is drawn, and makes each one cluster: its glyphs are no
/// longer in the order of its characters, so no part of it can be told apart in the text.
fn reorder_syllables(items: &mut [Item]) {
    let is_khmer = |item: &Item| is_script_codepoint(SoutheastAsianScript::Khmer, item.0);
    let mut start = 0;
    while start < items.len() {
        if !is_khmer(&items[start]) {
            start += 1;
            continue;
        }
        let mut end = start + 1;
        while end < items.len() && is_khmer(&items[end]) && !is_khmer_base_start(items, end) {
            end += 1;
        }
        let has_base = is_khmer_base_start(items, start);
        let syllable = &mut items[start..end];
        let cluster = syllable[0].1.cluster;
        for (_, glyph) in syllable.iter_mut() {
            glyph.cluster = cluster;
        }
        if has_base {
            reorder_syllable(syllable);
        }
        start = end;
    }
}

/// Moves the leg of RO and the left vowel of one syllable before its base, wherever they stand
/// among its signs: a syllable may have another leg before the leg of RO.
fn reorder_syllable(syllable: &mut [Item]) {
    let mut legs = 0;
    for index in 1..syllable.len() {
        let codepoint = syllable[index].0;
        if codepoint == COENG && legs < 2 && index + 1 < syllable.len() {
            legs += 1;
            if syllable[index + 1].0 == RO {
                syllable[..index + 2].rotate_right(2);
                legs = 2;
            }
        } else if is_left_vowel(codepoint) {
            syllable[..=index].rotate_right(1);
        }
    }
}

fn position(
    face: &SfntFace<'_>,
    glyphs: &mut [LayoutGlyph],
    gdef: &Gdef,
    gpos: &LayoutTableState,
) -> Result<(), SfntError> {
    for tag in [DIST_TAG, KERN_TAG] {
        apply_gpos(face, glyphs, gdef, Some(gpos), KHMR_TAG, None, std::slice::from_ref(&tag))?;
    }
    let table = gpos.table(face)?;
    // Contextual positioning (types 7 and 8) is not run: those lookups are passed over.
    for index in &gpos.khmer_lookups[0] {
        let lookup = gpos.lookup(*index)?;
        if matches!(lookup.lookup_type, 1 | 9) {
            for glyph in glyphs.iter_mut() {
                if gdef.ignores(glyph.glyph_id, lookup.lookup_flags)? {
                    continue;
                }
                for offset in lookup.subtable_offsets.iter() {
                    if let Some(adjustment) =
                        single_position_adjustment(table, *offset, lookup.lookup_type, glyph.glyph_id, 0)?
                    {
                        glyph.x_offset += adjustment.x_placement;
                        glyph.y_offset += adjustment.y_placement;
                        glyph.x_advance += adjustment.x_advance;
                        glyph.y_advance += adjustment.y_advance;
                        break;
                    }
                }
            }
        }
        if matches!(lookup.lookup_type, 4 | 6 | 9) {
            attach_marks(table, glyphs, gdef, lookup)?;
        }
    }
    Ok(())
}

/// Places the marks one lookup covers. A lookup that comes later in the font replaces what an
/// earlier one said of the same mark, which is how a sign under a base moves below a leg.
fn attach_marks(
    table: &[u8],
    glyphs: &mut [LayoutGlyph],
    gdef: &Gdef,
    lookup: &LookupState,
) -> Result<(), SfntError> {
    for mark in 1..glyphs.len() {
        if gdef.ignores(glyphs[mark].glyph_id, lookup.lookup_flags)? {
            continue;
        }
        let previous_is_mark = gdef.class(glyphs[mark - 1].glyph_id)? == MARK_CLASS;
        let mut base = None;
        for candidate in (0..mark).rev() {
            if gdef.class(glyphs[candidate].glyph_id)? != MARK_CLASS {
                base = Some(candidate);
                break;
            }
        }
        for offset in lookup.subtable_offsets.iter() {
            let subtable = slice_from(table, *offset, GPOS_TAG)?;
            let mark_id = glyphs[mark].glyph_id;
            let mut found = None;
            if let Some(base) = base {
                let base_id = glyphs[base].glyph_id;
                found = mark_to_base_adjustment_for_lookup(subtable, lookup.lookup_type, mark_id, base_id, 0)?
                    .map(|adjustment| (base, adjustment));
            }
            if found.is_none() && previous_is_mark {
                let below_id = glyphs[mark - 1].glyph_id;
                found = mark_to_mark_adjustment_for_lookup(subtable, lookup.lookup_type, mark_id, below_id, 0)?
                    .map(|adjustment| (mark - 1, adjustment));
            }
            if let Some((anchor, (x, y))) = found {
                // The mark is drawn from where the pen is after everything since its anchor.
                let pen: i32 = glyphs[anchor..mark].iter().map(|glyph| glyph.x_advance).sum();
                glyphs[mark].x_offset = glyphs[anchor].x_offset + x - pen;
                glyphs[mark].y_offset = glyphs[anchor].y_offset + y;
                break;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reordered(text: &str) -> String {
        let mut items: Vec<Item> = Vec::new();
        for (cluster, codepoint) in text.char_indices() {
            if is_two_sided_vowel(codepoint) {
                items.push((VOWEL_E, LayoutGlyph::from_glyph_id(0, cluster, 0)));
            }
            items.push((codepoint, LayoutGlyph::from_glyph_id(0, cluster, 0)));
        }
        reorder_syllables(&mut items);
        assert!(
            items.windows(2).all(|pair| pair[0].1.cluster <= pair[1].1.cluster),
            "the clusters of {text} must stay in order"
        );
        items.iter().map(|(codepoint, _)| *codepoint).collect()
    }

    #[test]
    fn the_leg_of_ro_goes_first_past_another_leg() {
        // NO, leg of TA, leg of RO: the leg of RO is drawn before NO.
        assert_eq!(reordered("ន\u{17d2}ត\u{17d2}រ"), "\u{17d2}រន\u{17d2}ត");
        assert_eq!(reordered("ក\u{17d2}រ"), "\u{17d2}រក");
    }

    #[test]
    fn a_left_vowel_goes_before_the_leg_of_ro() {
        assert_eq!(
            reordered("ញ\u{17d2}ច\u{17d2}រ\u{17c2}"),
            "\u{17c2}\u{17d2}រញ\u{17d2}ច"
        );
        assert_eq!(reordered("ខ\u{17d2}ម\u{17c1}"), "\u{17c1}ខ\u{17d2}ម");
    }

    #[test]
    fn a_two_sided_vowel_leaves_its_right_part_in_place() {
        assert_eq!(reordered("ក\u{17c5}"), "\u{17c1}ក\u{17c5}");
        assert_eq!(reordered("ង\u{17d2}ក\u{17be}"), "\u{17c1}ង\u{17d2}ក\u{17be}");
    }

    #[test]
    fn signs_without_a_base_stay_where_they_are() {
        for text in ["\u{17c1}", "\u{17d2}", "\u{17d2}រ", "\u{17c1}\u{17d2}រក", "ក\u{17d2}", "1\u{17c1}ក"] {
            assert_eq!(reordered(text), text);
        }
    }

    #[test]
    fn only_one_leg_of_ro_goes_before_the_base() {
        assert_eq!(reordered("ក\u{17d2}រ\u{17d2}រ"), "\u{17d2}រក\u{17d2}រ");
    }

    /// Glyph, advance, and offsets of each glyph, as HarfBuzz gives them for the same face.
    #[test]
    fn words_are_shaped_as_harfbuzz_shapes_them() {
        let words: &[(&str, &[(u16, i32, i32, i32)])] = &[
            (
                "កន្ត្រក",
                &[(3632, 604, 0, 0), (3696, 292, 0, 0), (3651, 589, 0, 0), (3890, 0, -3, 0), (3632, 604, 0, 0)],
            ),
            (
                "ខ្មែរ",
                &[(3709, 312, 0, 0), (3633, 590, 0, 0), (3898, 0, 17, 0), (3658, 338, 0, 0)],
            ),
            (
                "ក្នុង",
                &[(3632, 604, 0, 0), (3894, 0, -19, 0), (3950, 0, -59, 0), (3636, 592, 0, 0)],
            ),
            (
                "ប្រព័ន្ធ",
                &[(3688, 292, 0, 0), (3652, 620, 0, 0), (3654, 600, 0, 0), (3962, 0, 8, 0), (3651, 589, 0, 0), (3893, 0, -3, 0)],
            ),
            (
                "ស្ត្រី",
                &[(3688, 292, 0, 0), (3663, 903, 0, 0), (3890, 0, -11, 0), (3938, 0, 26, 0)],
            ),
            (
                "សង្គ្រាម",
                &[(3663, 903, 0, 0), (3696, 292, 0, 0), (3721, 907, 0, 0), (3879, 0, -324, 0), (3656, 620, 0, 0)],
            ),
            (
                "កញ្ច្រែង",
                &[(3632, 604, 0, 0), (3709, 328, 0, 0), (3688, 292, 0, 0), (3667, 893, 0, 0), (3881, 0, 0, 0), (3636, 592, 0, 0)],
            ),
            (
                "អង្គ្លេស",
                &[(3666, 645, 0, 0), (3708, 328, 0, 0), (3636, 592, 0, 0), (3879, 0, -9, 0), (3932, 0, -26, 0), (3663, 903, 0, 0)],
            ),
            (
                "ចន្ទ្រា",
                &[(3637, 614, 0, 0), (3696, 292, 0, 0), (3736, 904, 0, 0), (3892, 0, -318, 0)],
            ),
            (
                "ត្រៀម",
                &[(3708, 328, 0, 0), (3688, 292, 0, 0), (3647, 604, 0, 0), (3701, 277, 0, 0), (3656, 620, 0, 0)],
            ),
            (
                "ម៉ោង",
                &[(3708, 328, 0, 0), (3741, 925, 0, 0), (3955, 0, -395, 0), (3636, 592, 0, 0)],
            ),
            (
                "បង្កើត",
                &[(3652, 620, 0, 0), (3708, 328, 0, 0), (3636, 592, 0, 0), (3877, 0, -9, 0), (3938, 0, 16, 0), (3647, 604, 0, 0)],
            ),
            (
                "កៅអី",
                &[(3708, 328, 0, 0), (3753, 919, 0, 0), (3666, 645, 0, 0), (3938, 0, 26, 0)],
            ),
            (
                "ក្រៅ",
                &[(3708, 328, 0, 0), (3688, 292, 0, 0), (3753, 919, 0, 0)],
            ),
            (
                "ញ៉ាំ",
                &[(3726, 1208, 0, 0), (3950, 0, -339, 0), (2538, 0, 0, 0), (3954, 0, 0, 0)],
            ),
            (
                "ស៊ី",
                &[(3663, 903, 0, 0), (3947, 0, -37, 0), (3938, 0, 26, 0)],
            ),
        ];
        let face = SfntFace::from_bytes(include_bytes!("../../../fonts/GoogleSans-Regular.ttf"), 0)
            .expect("the bundled face parses");
        for (word, expected) in words {
            let run = crate::aimer_font::shape_run_with_options(&face, word, None, false)
                .expect("the face is well formed")
                .expect("the face has Khmer");
            let shaped: Vec<_> = run
                .glyphs
                .iter()
                .map(|glyph| (glyph.glyph_id, glyph.x_advance, glyph.x_offset, glyph.y_offset))
                .collect();
            assert_eq!(shaped, *expected, "{word}");
        }
    }
}
