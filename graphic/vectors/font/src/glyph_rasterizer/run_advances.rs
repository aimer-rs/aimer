//! Advances of the characters of one measured run.
//!
//! Measuring text asks for the advance of every character, and resolving a
//! character to a glyph is the expensive part of that: the family's best face,
//! its glyph index, and the weight to address it at, all before the advance
//! cache is even consulted. Running prose uses a few dozen distinct characters
//! over hundreds of positions, so almost every one of those resolutions repeats
//! an answer the previous paragraph's measurement already found.

use super::{FontId, GlyphRasterizer};
use crate::font::{FontFamily, FontStyle, FontWeight};

/// How many styles' ASCII advances a rasterizer remembers at once.
///
/// A window rarely draws more than a handful of text styles at a time (body,
/// bold, italic, a few sizes); past this the oldest is dropped, which only
/// costs it resolving its characters again.
const MAX_REMEMBERED_STYLES: usize = 8;

/// How many tables of [`WideAdvances`] a rasterizer keeps at once. Fewer than the ASCII ones,
/// because each is 32 KiB.
const MAX_REMEMBERED_WIDE: usize = 4;

/// What the ASCII advances of one text style are remembered under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AsciiAdvanceKey {
    family: FontFamily,
    /// Bits, not a float: sizes are compared exactly, as the advance cache
    /// that sits behind them compares them.
    size_bits: u32,
    weight: FontWeight,
    style: FontStyle,
}

impl AsciiAdvanceKey {
    #[inline]
    fn new(font_size: f32, family: FontFamily, weight: FontWeight, style: FontStyle) -> Self {
        Self {
            family,
            size_bits: font_size.to_bits(),
            weight,
            style,
        }
    }
}

/// What a table of [`WideAdvances`] is remembered under: everything a fallback answer can
/// depend on besides the character.
///
/// The list of fallback faces is not part of it. Faces are tried in order and are only ever
/// appended, so a face that answered first still does after another one is adopted; the paths
/// that remove or replace faces clear the tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct WideAdvanceKey {
    style: AsciiAdvanceKey,
    /// The weight the run's faces are chosen and drawn at.
    run_weight: u16,
    /// The first fallback face that covers the script of the run, for a run with ideographs.
    ///
    /// Such a run asks for a face covering its own characters, so each paragraph has a
    /// requirement of its own; but whatever the requirement, an ideograph this face maps is
    /// drawn by it, since no earlier face qualifies.
    script_face: Option<FontId>,
    /// Whether the run may use the bundled Japanese face. Resolving an ideograph of such a run
    /// is also what loads that face, so an answer from another run must not stand in for it:
    /// the face would join the list later than it does without a table.
    skips_bundled_cjk: bool,
}

/// Advances of characters beyond ASCII: a direct-mapped table indexed by the low bits of the
/// character. Two characters sharing a slot evict each other, which costs a resolution.
#[derive(Clone)]
pub(super) struct WideAdvances {
    slots: Box<[(u32, f32)]>,
    /// The glyph each advance was read from. Ideographs are one em wide in every face, so
    /// comparing advances alone would not notice one remembered from the wrong face.
    #[cfg(test)]
    glyphs: std::collections::HashMap<char, super::GlyphKey>,
}

impl WideAdvances {
    const SLOTS: usize = 4096;
    /// No character has this code.
    const EMPTY: u32 = u32::MAX;

    fn new() -> Self {
        Self {
            slots: vec![(Self::EMPTY, 0.0); Self::SLOTS].into_boxed_slice(),
            #[cfg(test)]
            glyphs: Default::default(),
        }
    }

    #[inline(always)]
    fn get(&self, codepoint: char) -> Option<f32> {
        let (known, advance) = self.slots[codepoint as usize & (Self::SLOTS - 1)];
        if known == codepoint as u32 { Some(advance) } else { None }
    }

    fn insert(&mut self, codepoint: char, advance: f32) {
        self.slots[codepoint as usize & (Self::SLOTS - 1)] = (codepoint as u32, advance);
    }
}

/// Whether a run may use a table of [`WideAdvances`].
enum Wide {
    /// The run keeps to itself.
    Unshared,
    /// No character has needed one yet.
    Unasked,
    Open(WideAdvances, WideAdvanceKey, u64),
}

/// The advances of the characters of one measured run.
///
/// Measuring text asks for the advance of every character, and resolving a
/// character to a glyph is the expensive part of that: the family's best face,
/// its glyph index, and the weight to address it at, all before the advance
/// cache is even consulted. Running prose uses a few dozen distinct characters
/// over hundreds of positions, so almost every one of those resolutions repeats
/// an answer the previous paragraph's measurement already found.
///
/// A run is one call to measure text: the style and size are fixed, and so is
/// the script run announced by [`GlyphRasterizer::begin_script_run`], which is
/// all that a character's glyph can depend on besides the character. An
/// advance remembered here is therefore the one the rasterizer would give again,
/// and measuring through a `RunAdvances` gives exactly the widths measuring
/// without one does. Create one per run: it must not outlive the script run or
/// be shared between styles.
///
/// ASCII is remembered in a table of 128 entries, which costs less to build and ask
/// than a hash map does to hold the handful of characters a line uses. Other
/// characters are only remembered by a run that shares, in a larger table that
/// is opened when the first of them is met.
///
/// # Remembering across runs
///
/// [`RunAdvances::new`] forgets everything when the run ends. [`RunAdvances::begin`]
/// and [`RunAdvances::finish`] instead hand the table back to the rasterizer, so
/// the next run of the same style starts with every character the earlier ones
/// met. That is only done where the answer cannot depend on the run: the text
/// announced no script requirement and no kana, so the weight a glyph is
/// addressed at is the style's own, and only for characters the family's own
/// face covers, so which fallback lanes are loaded cannot matter. Anything else
/// keeps the run-local behaviour.
///
/// Characters beyond ASCII do depend on the run, so their table is shared only
/// between runs that agree on everything that decides a face; see
/// `WideAdvanceKey`. A character whose answer may still change as faces are
/// loaded, such as a color emoji, is never remembered.
pub struct RunAdvances {
    ascii: [f32; 128],
    /// The style whose table this is, when it came from the rasterizer and may
    /// go back to it. Cleared the moment a character is answered by anything
    /// but the family's own face.
    shared: Option<(AsciiAdvanceKey, u64)>,
    wide: Wide,
}

impl RunAdvances {
    /// An empty memory, for one run.
    #[inline]
    pub fn new() -> Self {
        Self {
            ascii: [f32::NAN; 128],
            shared: None,
            wide: Wide::Unshared,
        }
    }

    /// A memory for one run that starts with what earlier runs of the same
    /// style learned, when that is exact.
    ///
    /// Call it after [`GlyphRasterizer::begin_script_run`], which decides
    /// whether it is, and end the run with [`RunAdvances::finish`]. Every
    /// [`RunAdvances::advance`] of the run must use the style given here.
    pub fn begin(
        rasterizer: &mut GlyphRasterizer,
        font_size: f32,
        family: FontFamily,
        weight: FontWeight,
        style: FontStyle,
    ) -> Self {
        let mut run = Self::new();
        run.wide = Wide::Unasked;
        let key = AsciiAdvanceKey::new(font_size, family, weight, style);
        if let Some((table, revision)) = rasterizer.take_ascii_advances(key) {
            run.ascii = table;
            run.shared = Some((key, revision));
        }
        run
    }

    /// Ends a run begun with [`RunAdvances::begin`], keeping what it learned for
    /// the next run of the same style. A no-op for a run that could not share.
    pub fn finish(self, rasterizer: &mut GlyphRasterizer) {
        if let Some((key, revision)) = self.shared {
            rasterizer.store_ascii_advances(key, revision, self.ascii);
        }
        if let Wide::Open(table, key, revision) = self.wide {
            rasterizer.store_wide_advances(key, revision, table);
        }
    }

    /// The advance of `codepoint` in the run's style.
    ///
    /// Always inlined: a remembered character is one array read, and in a debug
    /// build a call per character of every measured paragraph costs more than
    /// the read does. Only the first sight of a character leaves the caller.
    #[inline(always)]
    pub fn advance(
        &mut self,
        rasterizer: &mut GlyphRasterizer,
        codepoint: char,
        font_size: f32,
        family: FontFamily,
        weight: FontWeight,
        style: FontStyle,
    ) -> f32 {
        let index = codepoint as usize;
        if index >= self.ascii.len() {
            if let Wide::Open(table, ..) = &self.wide
                && let Some(width) = table.get(codepoint)
            {
                return width;
            }
            return self.resolve_wide(rasterizer, codepoint, font_size, family, weight, style);
        }
        // `NaN` marks a character not asked for yet; an advance is never `NaN`.
        if self.ascii[index].is_nan() {
            self.ascii[index] = self.resolve(rasterizer, codepoint, font_size, family, weight, style);
        }
        self.ascii[index]
    }

    #[cold]
    fn resolve(
        &mut self,
        rasterizer: &mut GlyphRasterizer,
        codepoint: char,
        font_size: f32,
        family: FontFamily,
        weight: FontWeight,
        style: FontStyle,
    ) -> f32 {
        // Checked here, once per distinct character, rather than in `advance`,
        // where it would cost every character of every run in a debug build.
        debug_assert!(
            self.shared
                .is_none_or(|(key, _)| { key == AsciiAdvanceKey::new(font_size, family, weight, style) }),
            "a run's advances are for the style it began with"
        );
        if self.shared.is_some() {
            if let Some(width) = rasterizer.family_face_advance(codepoint, font_size, family, weight, style) {
                return width;
            }
            // Answered by the fallback chain: this table is no longer one other
            // runs may start from.
            self.shared = None;
        }
        // A run beside ideographs has no ASCII memory to start from, but once its wide table
        // is open that one answers for the same weight.
        if let Wide::Open(table, ..) = &self.wide
            && let Some(width) = table.get(codepoint)
        {
            return width;
        }
        self.resolve_wide(rasterizer, codepoint, font_size, family, weight, style)
    }

    /// Resolves a character the wide table does not hold, and remembers it there when the
    /// answer is one every run sharing the table would get.
    #[cold]
    fn resolve_wide(
        &mut self,
        rasterizer: &mut GlyphRasterizer,
        codepoint: char,
        font_size: f32,
        family: FontFamily,
        weight: FontWeight,
        style: FontStyle,
    ) -> f32 {
        if matches!(self.wide, Wide::Unshared) {
            return rasterizer.advance_width_for_family(codepoint, font_size, family, weight, style);
        }
        let key = rasterizer.glyph_key_for_family_codepoint(codepoint, font_size, family, weight, style);
        let width = rasterizer.advance_for_key(key, font_size);
        if matches!(self.wide, Wide::Unasked) {
            let own_face = key.font_id == rasterizer.primary.id
                || rasterizer
                    .family_record(family, weight, style)
                    .is_some_and(|record| record.id == key.font_id);
            // Working out the weight of a run with ideographs or kana can itself load a
            // face. A character answered by a fallback face has already done that, in the
            // order it happens without a table; before one, asking would change that order.
            if own_face && !rasterizer.run_weight_is_plain() {
                return width;
            }
            let style = AsciiAdvanceKey::new(font_size, family, weight, style);
            self.wide = match rasterizer.take_wide_advances(style) {
                Some((table, key, revision)) => Wide::Open(table, key, revision),
                None => Wide::Unshared,
            };
        }
        if let Wide::Open(table, wide_key, _) = &mut self.wide
            && rasterizer.answer_is_shared(codepoint, key.font_id, wide_key)
        {
            table.insert(codepoint, width);
            #[cfg(test)]
            table.glyphs.insert(codepoint, key);
        }
        width
    }
}

impl GlyphRasterizer {
    /// The remembered ASCII advances of `key`, or an empty table for it, when
    /// the run announced by [`Self::begin_script_run`] may share them.
    ///
    /// Also the point where a changed font registry is noticed, which is what
    /// empties the remembered tables; the revision they were taken under comes
    /// back with the table.
    fn take_ascii_advances(&mut self, key: AsciiAdvanceKey) -> Option<([f32; 128], u64)> {
        self.refresh_registered_family_faces();
        // With no script requirement and no kana the weight a glyph is addressed
        // at is the style's own, whatever the surrounding text is.
        if !self.script_run.is_empty() || self.run_companion.is_some() {
            return None;
        }
        let table = match self.ascii_advances.iter().position(|(known, _)| *known == key) {
            Some(index) => self.ascii_advances.swap_remove(index).1,
            None => [f32::NAN; 128],
        };
        Some((table, self.registered_font_revision))
    }

    /// Keeps `table` for the next run of `key`'s style, unless the font
    /// registry changed while the run was measuring.
    fn store_ascii_advances(&mut self, key: AsciiAdvanceKey, revision: u64, table: [f32; 128]) {
        if revision != self.registered_font_revision {
            return;
        }
        if self.ascii_advances.len() >= MAX_REMEMBERED_STYLES {
            self.ascii_advances.remove(0);
        }
        self.ascii_advances.push((key, table));
    }

    /// Whether the announced run holds nothing that changes the weight its faces are asked for.
    fn run_weight_is_plain(&self) -> bool {
        self.script_run.is_empty() && self.run_companion.is_none()
    }

    /// The remembered advances for the announced run in `style`, or an empty table for it.
    ///
    /// `None` when no loaded face covers the script of the run: its characters are then
    /// chosen one by one, and nothing about them carries over to another run.
    fn take_wide_advances(&mut self, style: AsciiAdvanceKey) -> Option<(WideAdvances, WideAdvanceKey, u64)> {
        let run_weight = self.effective_run_weight(style.weight);
        let script_face = if self.script_run.is_empty() {
            None
        } else {
            Some(self.first_face_covering_run(run_weight)?)
        };
        let key = WideAdvanceKey {
            style,
            run_weight,
            script_face,
            skips_bundled_cjk: self.run_skips_bundled_cjk(),
        };
        let table = match self.wide_advances.iter().position(|(known, _)| *known == key) {
            Some(index) => self.wide_advances.remove(index).1,
            None => WideAdvances::new(),
        };
        Some((table, key, self.registered_font_revision))
    }

    /// Keeps `table` for the next run that agrees on `key`, unless the font registry changed
    /// while the run was measuring.
    fn store_wide_advances(&mut self, key: WideAdvanceKey, revision: u64, table: WideAdvances) {
        if revision != self.registered_font_revision {
            return;
        }
        if self.wide_advances.len() >= MAX_REMEMBERED_WIDE {
            self.wide_advances.remove(0);
        }
        self.wide_advances.push((key, table));
    }

    /// The first loaded fallback face an ideograph of the announced run is drawn by if it maps
    /// it, judged as [`Self::chain_glyph_for_codepoint`] judges them.
    fn first_face_covering_run(&mut self, run_weight: u16) -> Option<FontId> {
        let bundled_is_skipped = self.run_skips_bundled_cjk();
        let mut index = 0;
        while let Some((id, is_color)) = self
            .fallbacks
            .as_ref()
            .and_then(|faces| faces.get(index))
            .map(|face| (face.id, face.is_color))
        {
            index += 1;
            if !is_color
                && !(bundled_is_skipped && id == super::BUNDLED_CJK_FONT_ID)
                && self.font_covers_script(id, self.script_run)
                && self.face_matches_weight(id, run_weight)
            {
                return Some(id);
            }
        }
        None
    }

    /// Whether every run that agrees on `key` has `codepoint` drawn by `font_id`, the face
    /// this run resolved it to.
    fn answer_is_shared(&mut self, codepoint: char, font_id: FontId, key: &WideAdvanceKey) -> bool {
        let AsciiAdvanceKey {
            family, weight, style, ..
        } = key.style;
        let family_face = self.family_record(family, weight, style).map(|record| record.id);
        if let Some(own) = family_face
            && self.glyph_index_for_font(own, codepoint).is_some()
        {
            return own == font_id;
        }
        if self.glyph_index_for_font(self.primary.id, codepoint).is_some() {
            return font_id == self.primary.id;
        }
        // Only a face accepted outright is final: a color face, or one of another weight, gives
        // way to a better one adopted later.
        let requirement = self.requirement_for(codepoint);
        let accepted = matches!(
            self.chain_glyph_for_codepoint(codepoint, requirement, key.run_weight),
            Some((id, _, true)) if id == font_id
        );
        accepted && (requirement.is_empty() || key.script_face == Some(font_id))
    }

    /// The advance of `codepoint` when the family's own face covers it, else
    /// `None`. Needs the registered faces refreshed, as [`Self::take_ascii_advances`] does.
    fn family_face_advance(
        &mut self,
        codepoint: char,
        font_size: f32,
        family: FontFamily,
        weight: FontWeight,
        style: FontStyle,
    ) -> Option<f32> {
        #[cfg(test)]
        super::KEY_LOOKUPS.with(|count| count.set(count.get() + 1));
        let key = self.family_face_glyph_key(codepoint, font_size, family, weight, style)?;
        Some(self.advance_for_key(key, font_size))
    }
}

impl Default for RunAdvances {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glyph_rasterizer::key_lookups;

    const PROSE: &str = "Paragraph 12: The compositor keeps this decorated scrolling row on the \
        live culled path because its container owns clipping and hit-test bounds. Text shaping \
        is cached per width, while stable paint islands elsewhere can be retained automatically.";

    fn styles() -> [(FontFamily, FontWeight, FontStyle); 3] {
        [
            (FontFamily::SANS_SERIF, FontWeight::Normal, FontStyle::Normal),
            (FontFamily::SANS_SERIF, FontWeight::Bold, FontStyle::Italic),
            (FontFamily::MONOSPACE, FontWeight::Normal, FontStyle::Normal),
        ]
    }

    #[test]
    fn a_run_reports_the_advances_the_rasterizer_does() {
        // ASCII, accents, ideographs, an emoji, a tab and a newline: the ones
        // that are remembered and the ones that are not.
        let text = format!("{PROSE} é ü ñ 中文字 日本語 😀 \t\n end");
        for (family, weight, style) in styles() {
            let mut rasterizer = GlyphRasterizer::new();
            let mut run = RunAdvances::new();
            rasterizer.begin_script_run(&text, None);
            // The first sight of a character can load a fallback lane, and a lane loaded
            // later can change which face answers for a character met earlier: on a
            // system whose monochrome text face also covers 😀, the emoji is the color
            // face's until that lane is in the chain, and the text face's after. Each
            // character is therefore resolved once before the two ways of asking are
            // compared, so that both are asked in the same state of the chain.
            for c in text.chars() {
                rasterizer.advance_width_for_family(c, 16.0, family, weight, style);
            }
            let remembered: Vec<f32> = text
                .chars()
                .map(|c| run.advance(&mut rasterizer, c, 16.0, family, weight, style))
                .collect();
            let direct: Vec<f32> = text
                .chars()
                .map(|c| rasterizer.advance_width_for_family(c, 16.0, family, weight, style))
                .collect();
            rasterizer.end_script_run();
            assert_eq!(remembered, direct);
        }
    }

    #[test]
    fn a_run_resolves_each_ascii_character_once() {
        let mut rasterizer = GlyphRasterizer::new();
        let mut run = RunAdvances::new();
        let distinct = PROSE.chars().collect::<std::collections::BTreeSet<_>>().len();
        rasterizer.begin_script_run(PROSE, None);

        let before = key_lookups();
        for c in PROSE.chars() {
            run.advance(
                &mut rasterizer,
                c,
                16.0,
                FontFamily::SANS_SERIF,
                FontWeight::Normal,
                FontStyle::Normal,
            );
        }
        let lookups = key_lookups() - before;
        rasterizer.end_script_run();

        assert_eq!(
            lookups,
            distinct,
            "{lookups} glyph lookups for {} characters with {distinct} distinct ones",
            PROSE.chars().count()
        );
    }

    const SANS: FontFamily = FontFamily::SANS_SERIF;

    /// The width of `text` measured one character at a time, with no memory at
    /// all: what every memoized answer has to equal.
    fn direct_width(
        rasterizer: &mut GlyphRasterizer,
        text: &str,
        size: f32,
        family: FontFamily,
        weight: FontWeight,
        style: FontStyle,
    ) -> f32 {
        rasterizer.begin_script_run(text, None);
        let width = text
            .chars()
            .map(|c| rasterizer.advance_width_for_family(c, size, family, weight, style))
            .sum();
        rasterizer.end_script_run();
        width
    }

    fn measure(rasterizer: &mut GlyphRasterizer, text: &str, size: f32, weight: FontWeight, style: FontStyle) -> f32 {
        rasterizer.measure_text_for_family(text, size, SANS, weight, style, None)
    }

    #[test]
    fn a_later_measure_resolves_no_ascii_character_the_first_one_resolved() {
        let mut rasterizer = GlyphRasterizer::new();
        let first = measure(&mut rasterizer, PROSE, 16.0, FontWeight::Normal, FontStyle::Normal);

        // Different text, same characters, same style: nothing is left to resolve.
        let reversed: String = PROSE.chars().rev().collect();
        let before = key_lookups();
        let second = measure(&mut rasterizer, &reversed, 16.0, FontWeight::Normal, FontStyle::Normal);
        let again = measure(&mut rasterizer, PROSE, 16.0, FontWeight::Normal, FontStyle::Normal);

        assert_eq!(key_lookups() - before, 0, "a known character was resolved again");
        assert_eq!(again, first);
        // Summed in another order, so equal only up to rounding.
        assert!(
            (second - first).abs() < 1e-2,
            "the same characters in another order are the same width: {second} vs {first}"
        );
    }

    #[test]
    fn a_remembered_advance_is_never_for_another_style_or_size() {
        let mut rasterizer = GlyphRasterizer::new();
        let styles = [
            (16.0, FontWeight::Normal, FontStyle::Normal),
            (16.0, FontWeight::Bold, FontStyle::Normal),
            (16.0, FontWeight::Normal, FontStyle::Italic),
            (17.5, FontWeight::Normal, FontStyle::Normal),
        ];
        // Interleaved on purpose: a table keyed too loosely answers the second
        // pass with the first style's widths.
        for _ in 0..2 {
            for (size, weight, style) in styles {
                let measured = measure(&mut rasterizer, PROSE, size, weight, style);
                let direct = direct_width(&mut rasterizer, PROSE, size, SANS, weight, style);
                assert_eq!(measured, direct, "{size} {weight:?} {style:?}");
            }
        }
        // And they are different styles, so the test above is not vacuous.
        let regular = measure(&mut rasterizer, PROSE, 16.0, FontWeight::Normal, FontStyle::Normal);
        let larger = measure(&mut rasterizer, PROSE, 17.5, FontWeight::Normal, FontStyle::Normal);
        assert!(larger > regular);
    }

    #[test]
    fn every_style_in_use_keeps_its_own_memory() {
        let mut rasterizer = GlyphRasterizer::new();
        let styles = [
            (FontWeight::Normal, FontStyle::Normal),
            (FontWeight::Bold, FontStyle::Normal),
            (FontWeight::Normal, FontStyle::Italic),
        ];
        for (weight, style) in styles {
            measure(&mut rasterizer, PROSE, 16.0, weight, style);
        }
        let before = key_lookups();
        for (weight, style) in styles {
            measure(&mut rasterizer, PROSE, 16.0, weight, style);
        }
        assert_eq!(key_lookups() - before, 0, "alternating styles evicted each other");
    }

    #[test]
    fn a_registered_font_makes_the_rasterizer_resolve_again() {
        let mut rasterizer = GlyphRasterizer::new();
        let before_registration = measure(&mut rasterizer, PROSE, 16.0, FontWeight::Normal, FontStyle::Normal);

        rasterizer
            .register_font_bytes(super::super::PRIMARY_FONT.to_vec())
            .expect("the bundled primary face is a valid font");

        let before = key_lookups();
        let after_registration = measure(&mut rasterizer, PROSE, 16.0, FontWeight::Normal, FontStyle::Normal);
        assert!(
            key_lookups() > before,
            "a registration changes what faces exist; remembered answers must not survive it"
        );
        let direct = direct_width(
            &mut rasterizer,
            PROSE,
            16.0,
            SANS,
            FontWeight::Normal,
            FontStyle::Normal,
        );
        assert_eq!(after_registration, direct);
        assert_eq!(after_registration, before_registration);
    }

    #[test]
    fn only_a_bounded_number_of_styles_are_remembered() {
        let mut rasterizer = GlyphRasterizer::new();
        for step in 0..(3 * MAX_REMEMBERED_STYLES) {
            let size = 10.0 + step as f32;
            let measured = measure(&mut rasterizer, PROSE, size, FontWeight::Normal, FontStyle::Normal);
            let direct = direct_width(
                &mut rasterizer,
                PROSE,
                size,
                SANS,
                FontWeight::Normal,
                FontStyle::Normal,
            );
            assert_eq!(measured, direct);
            assert!(rasterizer.ascii_advances.len() <= MAX_REMEMBERED_STYLES);
        }
        assert_eq!(rasterizer.ascii_advances.len(), MAX_REMEMBERED_STYLES);
    }

    #[test]
    fn a_run_with_kana_neither_reads_nor_poisons_the_memory() {
        let mut rasterizer = GlyphRasterizer::new();
        let plain = measure(&mut rasterizer, "abc", 16.0, FontWeight::Bold, FontStyle::Normal);

        // Kana name a companion face, which can change the weight an ASCII
        // letter is addressed at; this run must resolve for itself.
        let before = key_lookups();
        let mixed = "abc あ";
        let measured = measure(&mut rasterizer, mixed, 16.0, FontWeight::Bold, FontStyle::Normal);
        assert!(
            key_lookups() - before >= 4,
            "a, b, c and the kana are resolved in the run"
        );
        let direct = direct_width(&mut rasterizer, mixed, 16.0, SANS, FontWeight::Bold, FontStyle::Normal);
        assert_eq!(measured, direct);

        // Plain text afterwards still gets exactly what it got before.
        let again = measure(&mut rasterizer, "abc", 16.0, FontWeight::Bold, FontStyle::Normal);
        assert_eq!(again, plain);
    }

    // Needs a system face covering simplified Chinese, which only this backend looks up.
    #[cfg(all(target_os = "macos", feature = "apple-core-text"))]
    const HAN: &str = "布局系统先测量每一个子元素，然后把它们放到正确的位置上。这一步不会再次测量文字";

    #[cfg(all(target_os = "macos", feature = "apple-core-text"))]
    #[test]
    fn a_later_chinese_measure_resolves_no_character_the_first_one_resolved() {
        let mut rasterizer = GlyphRasterizer::new();
        // The first run finds the faces; the second starts with them known.
        measure(&mut rasterizer, HAN, 16.0, FontWeight::Normal, FontStyle::Normal);
        measure(&mut rasterizer, HAN, 16.0, FontWeight::Normal, FontStyle::Normal);

        // Another paragraph of the same characters, so another script requirement.
        let reversed: String = HAN.chars().rev().collect();
        let before = key_lookups();
        let measured = measure(&mut rasterizer, &reversed, 16.0, FontWeight::Normal, FontStyle::Normal);
        let lookups = key_lookups() - before;

        // The first fallback character of a run is what tells which memory it may use.
        assert!(
            lookups <= 2,
            "{lookups} characters of {} were resolved again",
            reversed.chars().count()
        );
        let direct = direct_width(
            &mut rasterizer,
            &reversed,
            16.0,
            SANS,
            FontWeight::Normal,
            FontStyle::Normal,
        );
        assert_eq!(measured, direct);
    }

    /// Runs one seeded sequence of measures and registry changes on two rasterizers, one that
    /// remembers and one that never does, and expects every character's advance to agree.
    fn simulate(seed: u64, steps: usize) -> usize {
        use crate::font::TextLanguage;

        // The long one alone fills a script requirement, so what follows it is not part of it.
        const PIECES: [&str; 18] = [
            "一二三四五六七八九十人大",
            "们说",
            "峠働",
            "骨吗",
            "你好",
            "吗这顶",
            "时時",
            "直骨角",
            "漢字",
            "あの",
            "カナ",
            "한국어",
            "abc 12",
            "é ü ñ",
            "Привет",
            "，。「」",
            "😀⏺",
            "ไทย",
        ];
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = |bound: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 33) as usize % bound
        };
        let (mut remembering, mut plain) = (GlyphRasterizer::new(), GlyphRasterizer::new());
        // A Japanese face ahead of the system's, on half of the seeds: it has some of the
        // ideographs and not others, so which face draws one depends on its neighbours.
        if seed % 2 == 0 {
            for rasterizer in [&mut remembering, &mut plain] {
                rasterizer
                    .register_font_bytes(super::super::BUNDLED_CJK_FONT.to_vec())
                    .expect("the bundled Japanese face is a valid font");
            }
        }
        let mut hits = 0;
        for step in 0..steps {
            match next(150) {
                0 => {
                    remembering.release_fallbacks();
                    plain.release_fallbacks();
                }
                1 => {
                    for rasterizer in [&mut remembering, &mut plain] {
                        rasterizer
                            .register_font_bytes(super::super::PRIMARY_FONT.to_vec())
                            .expect("the bundled primary face is a valid font");
                    }
                }
                _ => {}
            }
            let text: String = (0..1 + next(5)).map(|_| PIECES[next(PIECES.len())]).collect();
            // Mostly one style, so that what a run leaves behind is used before it is evicted.
            let common = next(4) != 0;
            let mut pick = |options: usize| if common { 0 } else { next(options) };
            let (family, weight, style) = (
                [FontFamily::SANS_SERIF, FontFamily::MONOSPACE][pick(2)],
                [FontWeight::Normal, FontWeight::Bold, FontWeight::Value(300)][pick(3)],
                [FontStyle::Normal, FontStyle::Italic][pick(2)],
            );
            let size = [14.0, 17.5][pick(2)];
            let language = [
                None,
                Some(TextLanguage::Chinese),
                Some(TextLanguage::Japanese),
                Some(TextLanguage::Korean),
            ][next(4)];

            remembering.begin_script_run(&text, language);
            let mut run = RunAdvances::begin(&mut remembering, size, family, weight, style);
            let mut glyphs = Vec::new();
            let mut remembered = Vec::new();
            for c in text.chars() {
                // What the table is about to answer from, when it is.
                glyphs.push(match &run.wide {
                    Wide::Open(table, ..) if table.get(c).is_some() => table.glyphs.get(&c).copied(),
                    _ => None,
                });
                remembered.push(run.advance(&mut remembering, c, size, family, weight, style));
            }
            run.finish(&mut remembering);
            remembering.end_script_run();

            plain.begin_script_run(&text, language);
            let context =
                format!("seed {seed} step {step}: {text:?} {family:?} {size} {weight:?} {style:?} {language:?}");
            let mut direct = Vec::new();
            for (c, glyph) in text.chars().zip(glyphs) {
                direct.push(plain.advance_width_for_family(c, size, family, weight, style));
                if let Some(glyph) = glyph {
                    let resolved = plain.glyph_key_for_family_codepoint(c, size, family, weight, style);
                    assert_eq!(glyph, resolved, "{c} at {context}");
                    hits += 1;
                }
            }
            plain.end_script_run();
            assert_eq!(remembered, direct, "{context}");
        }
        hits
    }

    /// Found an answer cached for a run with kana being reused for one without; see
    /// `an_ideograph_resolved_beside_kana_is_resolved_again_without_them`.
    const KANA_REUSE_SEED: u64 = 2127;

    #[test]
    fn remembered_advances_are_the_resolved_ones_in_any_order_of_runs() {
        let hits: usize = (1..=12).map(|seed| simulate(seed, 80)).sum::<usize>() + simulate(KANA_REUSE_SEED, 120);
        // Otherwise the comparison above compared nothing.
        assert!(hits > 500, "only {hits} answers came from the memory");
    }

    /// `ADVANCE_SEED=<first> ADVANCE_SEEDS=<count>` choose the sweep.
    #[test]
    #[ignore = "long random sweep"]
    fn remembered_advances_sweep() {
        let read = |name: &str, default| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default);
        let first: u64 = read("ADVANCE_SEED", 1_000);
        for seed in first..first + read("ADVANCE_SEEDS", 200) {
            simulate(seed, 120);
        }
    }
}
