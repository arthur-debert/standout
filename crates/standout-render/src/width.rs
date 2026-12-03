//! Authoritative terminal text-width calculation.
//!
//! A [`WidthCalculator`] is the width policy of one render: every measurement,
//! pad, cut and wrap in the workspace asks it, so they agree by construction.
//!
//! Text is measured as whole Unicode sequences, never as a sum of characters:
//! a variation selector, a ZWJ sequence, a flag or a ligature has the width of
//! the complete sequence, and a cut falls only between grapheme clusters. The
//! three measurements differ in what they ignore: `text_width` nothing,
//! `display_width` terminal control sequences, `visible_width` style tags too.
//!
//! Two settings refine the Unicode answer. Unicode assigns some characters an
//! "ambiguous" East Asian width; Standout does not infer a locale, so the
//! application chooses one column ([`AmbiguousWidth::Narrow`], the default) or
//! two. [`GlyphWidths`] states the columns a terminal really gives a glyph,
//! keyed by one complete grapheme: `⏲` and `⏲️` are different keys, and an
//! entry applies to exactly the sequence it spells.
//!
//! A policy set on [`TargetProperties`](crate::TargetProperties) is the
//! caller's explicit choice for that render and wins; left unset, the `App` or
//! `Renderer` doing the render supplies its own.

use crate::tabular::TruncateAt;
use serde::{Deserialize, Serialize};
use standout_bbparser::ansi::strip_escapes;
use standout_bbparser::StyledText;
use std::sync::{Arc, RwLock};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AmbiguousWidth {
    #[default]
    Narrow,
    Wide,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GlyphWidths(Arc<[(Box<str>, u8)]>);

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid glyph width for {glyph:?}: {reason}")]
pub struct GlyphWidthError {
    glyph: String,
    reason: &'static str,
}

impl GlyphWidths {
    pub fn new<G: AsRef<str>>(
        entries: impl IntoIterator<Item = (G, u8)>,
    ) -> Result<Self, GlyphWidthError> {
        let mut table: Vec<(Box<str>, u8)> = Vec::new();
        for (glyph, width) in entries {
            let glyph = glyph.as_ref();
            let reason = if glyph.graphemes(true).count() != 1
                || glyph.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                "a key is one non-whitespace grapheme"
            } else if UnicodeWidthStr::width(glyph) == 0 {
                "a grapheme Unicode gives no width has no column to resize"
            } else if !(1..=2).contains(&width) {
                "a terminal draws a glyph in one or two columns"
            } else if table.iter().any(|(known, _)| &**known == glyph) {
                "the glyph is listed twice"
            } else {
                table.push((glyph.into(), width));
                continue;
            };
            return Err(GlyphWidthError {
                glyph: glyph.to_owned(),
                reason,
            });
        }
        Ok(Self(table.into()))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn get(&self, glyph: &str) -> Option<usize> {
        self.0
            .iter()
            .find(|(key, _)| &**key == glyph)
            .map(|&(_, width)| usize::from(width))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WidthCalculator {
    ambiguous_width: AmbiguousWidth,
    glyph_widths: GlyphWidths,
}

impl From<AmbiguousWidth> for WidthCalculator {
    fn from(ambiguous_width: AmbiguousWidth) -> Self {
        Self::new(ambiguous_width)
    }
}

impl From<&WidthCalculator> for WidthCalculator {
    fn from(policy: &WidthCalculator) -> Self {
        policy.clone()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RenderWidthSource(Arc<RwLock<(WidthCalculator, Option<usize>)>>);

pub(crate) struct RenderWidthGuard<'a> {
    source: &'a RenderWidthSource,
    previous: Option<(WidthCalculator, Option<usize>)>,
}

impl Drop for RenderWidthGuard<'_> {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            *self.source.0.write().unwrap() = previous;
        }
    }
}

impl RenderWidthSource {
    pub(crate) fn new(policy: impl Into<WidthCalculator>) -> Self {
        Self(Arc::new(RwLock::new((policy.into(), None))))
    }

    pub(crate) fn policy(&self) -> WidthCalculator {
        self.0.read().unwrap().0.clone()
    }

    pub(crate) fn terminal_width(&self) -> Option<usize> {
        self.0.read().unwrap().1
    }

    pub(crate) fn scoped(
        &self,
        policy: &WidthCalculator,
        terminal_width: Option<usize>,
    ) -> RenderWidthGuard<'_> {
        let previous = std::mem::replace(
            &mut *self.0.write().unwrap(),
            (policy.clone(), terminal_width),
        );
        RenderWidthGuard {
            source: self,
            previous: Some(previous),
        }
    }
}

impl WidthCalculator {
    pub fn new(ambiguous_width: AmbiguousWidth) -> Self {
        Self {
            ambiguous_width,
            glyph_widths: GlyphWidths::default(),
        }
    }

    pub fn ambiguous_width(&self) -> AmbiguousWidth {
        self.ambiguous_width
    }

    pub fn glyph_widths(&self) -> &GlyphWidths {
        &self.glyph_widths
    }

    pub fn with_ambiguous_width(mut self, ambiguous_width: AmbiguousWidth) -> Self {
        self.ambiguous_width = ambiguous_width;
        self
    }

    pub fn with_glyph_widths(mut self, glyph_widths: GlyphWidths) -> Self {
        self.glyph_widths = glyph_widths;
        self
    }

    pub fn char_width(&self, character: char) -> usize {
        self.text_width(character.encode_utf8(&mut [0; 4]))
    }

    pub fn text_width(&self, text: &str) -> usize {
        let mut remaining = text;
        let mut width = 0;
        if !self.glyph_widths.is_empty() {
            let mut start = 0;
            for (offset, glyph) in text.grapheme_indices(true) {
                if let Some(columns) = self.glyph_widths.get(glyph) {
                    width += self.unicode_width(&text[start..offset]) + columns;
                    start = offset + glyph.len();
                }
            }
            remaining = &text[start..];
        }
        width + self.unicode_width(remaining)
    }

    fn unicode_width(&self, text: &str) -> usize {
        match self.ambiguous_width {
            AmbiguousWidth::Narrow => UnicodeWidthStr::width(text),
            AmbiguousWidth::Wide => {
                let base = UnicodeWidthStr::width_cjk(text);
                let missing_ambiguous = text
                    .chars()
                    .filter(|&c| {
                        c.width() == Some(1)
                            && c.width_cjk() == Some(1)
                            && east_asian_width::is_ambiguous(c as u32)
                    })
                    .count();
                base + missing_ambiguous
            }
        }
    }

    pub fn display_width(&self, text: &str) -> usize {
        self.text_width(&strip_escapes(text))
    }

    pub fn visible_width(&self, text: &str) -> usize {
        self.text_width(&StyledText::parse(text).visible_text())
    }

    pub(crate) fn prefix_bytes(&self, text: &str, budget: usize) -> usize {
        self.fitting_bytes(text, budget, false)
    }

    pub(crate) fn suffix_bytes(&self, text: &str, budget: usize) -> usize {
        self.fitting_bytes(text, budget, true)
    }

    fn fitting_bytes(&self, text: &str, budget: usize, suffix: bool) -> usize {
        let mut limits = vec![0];
        let mut clusters = text.graphemes(true);
        let mut low = 0;
        loop {
            let checkpoint = limits.len().saturating_mul(2);
            while limits.len() < checkpoint {
                let glyph = if suffix {
                    clusters.next_back()
                } else {
                    clusters.next()
                };
                let Some(glyph) = glyph else { break };
                limits.push(limits.last().unwrap() + glyph.len());
            }
            let mut high = limits.len() - 1;
            let fits = |index: usize| {
                let len = limits[index];
                let candidate = if suffix {
                    &text[text.len() - len..]
                } else {
                    &text[..len]
                };
                self.text_width(candidate) <= budget
            };
            if fits(high) {
                if limits[high] == text.len() {
                    return text.len();
                }
                low = high;
                continue;
            }
            while high - low > 1 {
                let mid = low + (high - low) / 2;
                if fits(mid) {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            return limits[low];
        }
    }

    pub(crate) fn truncate_display(
        &self,
        text: &str,
        max_width: usize,
        marker: &str,
        at: TruncateAt,
    ) -> String {
        let styled = (StyledText::from_ansi(text), StyledText::from_ansi(marker));
        self.truncate_styled((text, &styled.0), (marker, &styled.1), max_width, at)
    }

    pub(crate) fn truncate_visible(
        &self,
        text: &str,
        max_width: usize,
        marker: &str,
        at: TruncateAt,
    ) -> String {
        let styled = (StyledText::parse(text), StyledText::parse(marker));
        self.truncate_styled((text, &styled.0), (marker, &styled.1), max_width, at)
    }

    fn truncate_styled(
        &self,
        (text, styled): (&str, &StyledText<'_>),
        (marker, styled_marker): (&str, &StyledText<'_>),
        max_width: usize,
        at: TruncateAt,
    ) -> String {
        let visible = styled.visible_text();
        if self.text_width(&visible) <= max_width {
            return text.to_owned();
        }
        let visible_marker = styled_marker.visible_text();
        let marker_width = self.text_width(&visible_marker);
        if max_width == marker_width {
            return marker.to_owned();
        }
        if max_width < marker_width {
            let end = self.prefix_bytes(&visible_marker, max_width);
            return styled_marker.select_range(0..visible_marker[..end].chars().count());
        }
        let available = max_width - marker_width;
        let (left, right) = match at {
            TruncateAt::Start => (0, available),
            TruncateAt::End => (available, 0),
            TruncateAt::Middle => (available / 2, available.div_ceil(2)),
        };
        let mut end = if left == 0 {
            0
        } else {
            self.prefix_bytes(&visible, left)
        };
        let mut start = if right == 0 {
            visible.len()
        } else {
            visible.len() - self.suffix_bytes(&visible[end..], right)
        };
        // A marker can form a new presentation sequence with its neighbor.
        while self.text_width(&[&visible[..end], &visible_marker, &visible[start..]].concat())
            > max_width
        {
            if let Some(glyph) = visible[..end].graphemes(true).next_back() {
                end -= glyph.len();
            } else if let Some(glyph) = visible[start..].graphemes(true).next() {
                start += glyph.len();
            } else {
                break;
            }
        }
        let prefix = styled.select_range(0..visible[..end].chars().count());
        let suffix = if start == visible.len() {
            String::new()
        } else {
            styled.select_range(visible[..start].chars().count()..visible.chars().count())
        };
        format!("{prefix}{marker}{suffix}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabular::{
        truncate_end_with_policy, truncate_middle_with_policy, truncate_start_with_policy,
    };
    use console::Style;
    use proptest::prelude::*;
    use standout_bbparser::{BBParser, TagTransform, UnknownTagBehavior};
    use std::collections::HashMap;

    const CUTS: [TruncateAt; 3] = [TruncateAt::End, TruncateAt::Start, TruncateAt::Middle];

    fn overrides() -> GlyphWidths {
        GlyphWidths::new([("⏲", 2), ("👩‍💻", 1), ("≈", 2), ("✈\u{fe0f}", 1)]).unwrap()
    }

    #[test]
    fn ambiguous_characters_follow_the_selected_policy() {
        let narrow = WidthCalculator::new(AmbiguousWidth::Narrow);
        let wide = WidthCalculator::new(AmbiguousWidth::Wide);

        assert_eq!(narrow.char_width('↦'), 1);
        assert_eq!(wide.char_width('↦'), 1); // EAW Neutral, not Ambiguous
        for character in ['≈', 'Δ'] {
            assert_eq!(narrow.char_width(character), 1);
            assert_eq!(wide.char_width(character), 2);
        }
        assert_eq!(narrow.text_width("↦ ≈ Δ"), 5);
        assert_eq!(wide.text_width("↦ ≈ Δ"), 7);
    }

    #[test]
    fn a_character_is_measured_as_the_text_it_spells() {
        let policy = WidthCalculator::new(AmbiguousWidth::Wide).with_glyph_widths(overrides());
        for character in [
            'a', '日', '≈', 'Δ', '⏲', '\u{301}', '\u{200d}', '\t', '\u{1b}',
        ] {
            assert_eq!(
                policy.char_width(character),
                policy.text_width(&character.to_string()),
                "{character:?}"
            );
        }
    }

    #[test]
    fn the_three_measurements_differ_only_in_what_they_ignore() {
        let wide = WidthCalculator::new(AmbiguousWidth::Wide);
        let text = "\x1b[31m[status]↦≈Δ[/status]\x1b[0m";
        assert_eq!(wide.visible_width(text), 5);
        assert_eq!(wide.display_width(text), 22);
        assert_eq!(wide.text_width("[status]↦≈Δ[/status]"), 22);
    }

    #[test]
    fn control_strings_occupy_no_columns() {
        let policy = WidthCalculator::default();
        let link = "\x1b]8;;https://example.com\x1b\\name\x1b]8;;\x1b\\";
        assert_eq!(policy.display_width(link), 4);
        assert_eq!(policy.visible_width(&format!("[a]{link}[/a]")), 4);
        assert_eq!(policy.display_width("\x1b]0;title\x07ab"), 2);
        assert_eq!(
            policy.truncate_display(&format!("{link} and more"), 3, "…", TruncateAt::End),
            "\x1b]8;;https://example.com\x1b\\na\x1b]8;;\x1b\\…"
        );
    }

    #[test]
    fn truncation_preserves_nested_semantic_styles() {
        let policy = WidthCalculator::default();
        let input = "[outer]ab[inner]cdef[/inner]ghij[/outer]";

        assert_eq!(
            policy.truncate_visible(input, 6, "…", TruncateAt::End),
            "[outer]ab[inner]cde[/inner][/outer]…"
        );
        assert_eq!(
            policy.truncate_visible(input, 6, "…", TruncateAt::Start),
            "…[outer][inner]f[/inner]ghij[/outer]"
        );
        assert_eq!(
            policy.truncate_visible(input, 6, "…", TruncateAt::Middle),
            "[outer]ab[/outer]…[outer]hij[/outer]"
        );
    }

    #[test]
    fn a_cut_next_to_a_literal_bracket_stays_balanced_and_in_budget() {
        let policy = WidthCalculator::default();
        for (input, width, expected) in [
            ("[outer]a\\[1] b[/outer] cdef", 3, "[outer]a\\[[/outer]…"),
            ("a\\[outer]cdef", 3, "a\\[…"),
            ("x\\\\[outer]yz[/outer]w", 3, "x\\\\…"),
        ] {
            for at in CUTS {
                let cut = policy.truncate_visible(input, width, "…", at);
                assert_eq!(
                    policy.visible_width(&cut),
                    width,
                    "{input:?} {at:?} {cut:?}"
                );
                assert_balanced(&cut);
            }
            assert_eq!(
                policy.truncate_visible(input, width, "…", TruncateAt::End),
                expected
            );
        }
    }

    #[test]
    fn visible_sequences_have_the_width_of_their_complete_text() {
        for ambiguous_width in [AmbiguousWidth::Narrow, AmbiguousWidth::Wide] {
            let policy = WidthCalculator::new(ambiguous_width);
            for (plain, tagged) in [
                ("⌚\u{fe0e}", "[outer]⌚[/outer]\u{fe0e}"),
                ("✈️", "✈[inner]\u{fe0f}[/inner]"),
                ("👩‍💻", "👩\x1b[31m‍💻\x1b[0m"),
                ("🇧🇷", "[outer]🇧[/outer]🇷"),
                ("لا", "[outer]ل[/outer]ا"),
                ("e\u{301}", "e[inner]\u{301}[/inner]"),
            ] {
                let expected = match ambiguous_width {
                    AmbiguousWidth::Narrow => UnicodeWidthStr::width(plain),
                    AmbiguousWidth::Wide => UnicodeWidthStr::width_cjk(plain),
                };
                assert_eq!(policy.text_width(plain), expected);
                assert_eq!(policy.visible_width(tagged), expected);
            }
        }
    }

    #[test]
    fn all_cuts_retain_complete_graphemes_and_balanced_styles() {
        let policy = WidthCalculator::default();
        let styled = "[outer]a👩[inner]‍💻[/inner]✈️z[/outer]";
        for (at, expected) in [
            (TruncateAt::End, "[outer]a👩[inner]‍💻[/inner][/outer]…"),
            (TruncateAt::Start, "…[outer]✈️z[/outer]"),
            (TruncateAt::Middle, "[outer]a[/outer]…[outer]z[/outer]"),
        ] {
            assert_eq!(policy.truncate_visible(styled, 4, "…", at), expected);
        }
        assert_eq!(
            policy.truncate_visible(styled, 1, "[outer]✈️[/outer]", TruncateAt::End),
            ""
        );
        assert_eq!(crate::tabular::truncate_end("✈️AB", 2, "…"), "…");
        assert_eq!(crate::tabular::truncate_start("A⌚\u{fe0e}B", 2, "…"), "…B");
    }

    #[test]
    fn a_marker_that_changes_the_adjacent_glyph_stays_within_budget() {
        assert_eq!(
            crate::tabular::truncate_end("✈xyz", 1, "\u{fe0f}"),
            "\u{fe0f}"
        );
        assert_eq!(crate::tabular::truncate_end("[a]x[/a]", 4, ""), "[a]x");
    }

    #[test]
    fn a_glyph_width_applies_to_exactly_the_sequence_it_spells() {
        let table = GlyphWidths::new([("⏲", 2), ("👩‍💻", 1), ("✈\u{fe0f}", 1)]).unwrap();
        let policy = WidthCalculator::default().with_glyph_widths(table);
        for (text, width) in [
            ("⏲", 2),
            ("⏲\u{fe0e}", 1),
            ("⏲\u{fe0f}", 2),
            ("👩‍💻", 1),
            ("👩", 2),
            ("✈\u{fe0f}", 1),
            ("✈", 1),
            ("✈\u{fe0e}", 1),
            ("لا⏲لا", 4),
            ("a⏲b👩‍💻c", 6),
        ] {
            assert_eq!(policy.text_width(text), width, "{text:?}");
            assert_eq!(
                policy.visible_width(&format!("[outer]{text}[/outer]")),
                width
            );
            assert_eq!(
                policy.display_width(&format!("\x1b[1m{text}\x1b[0m")),
                width
            );
        }
        assert_eq!(WidthCalculator::default().text_width("⏲"), 1);
    }

    #[test]
    fn glyph_widths_and_ambiguous_width_combine() {
        let policy = WidthCalculator::new(AmbiguousWidth::Wide)
            .with_glyph_widths(GlyphWidths::new([("Δ", 1), ("⏲", 2)]).unwrap());
        assert_eq!(policy.text_width("Δ"), 1);
        assert_eq!(policy.text_width("≈"), 2);
        assert_eq!(policy.text_width("⏲"), 2);
        assert_eq!(policy.text_width("Δ≈⏲a"), 6);
        assert_eq!(policy.ambiguous_width(), AmbiguousWidth::Wide);
        assert!(!policy.glyph_widths().is_empty());
    }

    #[test]
    fn a_glyph_table_owns_its_entries() {
        let table = {
            let configured = vec![(String::from("⏲"), 2u8)];
            GlyphWidths::new(configured).unwrap()
        };
        assert_eq!(
            WidthCalculator::default()
                .with_glyph_widths(table)
                .text_width("⏲"),
            2
        );
        assert!(GlyphWidths::new(Vec::<(&str, u8)>::new())
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_glyph_table_rejects_what_no_terminal_cell_can_hold() {
        for (glyph, width, reason) in [
            ("", 1, "one non-whitespace grapheme"),
            ("ab", 2, "one non-whitespace grapheme"),
            (" ", 2, "one non-whitespace grapheme"),
            ("\u{3000}", 1, "one non-whitespace grapheme"),
            ("\t", 1, "one non-whitespace grapheme"),
            ("\u{1b}", 1, "one non-whitespace grapheme"),
            ("\u{200b}", 1, "no width"),
            ("\u{200d}", 1, "no width"),
            ("\u{301}", 1, "no width"),
            ("⏲", 0, "one or two columns"),
            ("⏲", 3, "one or two columns"),
            ("⏲", 200, "one or two columns"),
        ] {
            let error = GlyphWidths::new([(glyph, width)]).unwrap_err();
            assert!(
                error.to_string().contains(reason),
                "{glyph:?} {width}: {error}"
            );
        }
        let error = GlyphWidths::new([("a", 1), ("a", 2)]).unwrap_err();
        assert_eq!(
            error.to_string(),
            "invalid glyph width for \"a\": the glyph is listed twice"
        );
    }

    fn sequence_text(max: usize) -> impl Strategy<Value = String> {
        prop::collection::vec(
            prop::sample::select(vec![
                "a",
                "Z",
                "0",
                " ",
                "Δ",
                "≈",
                "日",
                "本",
                "⌚\u{fe0e}",
                "✈\u{fe0f}",
                "✈",
                "⏲",
                "⏲\u{fe0f}",
                "👩\u{200d}💻",
                "👩",
                "\u{200d}",
                "\u{fe0f}",
                "\u{fe0e}",
                "🇧🇷",
                "🇧",
                "ل",
                "ا",
                "e\u{301}",
                "\u{301}",
            ]),
            0..max,
        )
        .prop_map(|fragments| fragments.concat())
    }

    fn tagged_text() -> impl Strategy<Value = String> {
        sequence_text(8).prop_recursive(4, 64, 4, |inner| {
            prop_oneof![
                (
                    prop::sample::select(vec!["outer", "inner", "match"]),
                    inner.clone()
                )
                    .prop_map(|(tag, content)| format!("[{tag}]{content}[/{tag}]")),
                prop::collection::vec(inner, 1..4).prop_map(|fragments| fragments.concat()),
            ]
        })
    }

    fn any_policy() -> impl Strategy<Value = WidthCalculator> {
        (
            prop::sample::select(vec![AmbiguousWidth::Narrow, AmbiguousWidth::Wide]),
            any::<bool>(),
        )
            .prop_map(|(ambiguous_width, overridden)| {
                let policy = WidthCalculator::new(ambiguous_width);
                if overridden {
                    policy.with_glyph_widths(overrides())
                } else {
                    policy
                }
            })
    }

    fn ansi_pair() -> impl Strategy<Value = (&'static str, &'static str)> {
        prop::sample::select(vec![
            ("\x1b[31m", "\x1b[0m"),
            ("\x1b(0", "\x1b(B"),
            ("\x1b)0", "\x1b)B"),
            ("\u{9b}31m", "\u{9b}0m"),
            ("\x1b]8;;https://example.com\x1b\\", "\x1b]8;;\x1b\\"),
            ("\x1b]0;title\x07", ""),
        ])
    }

    fn tag_styles() -> HashMap<String, Style> {
        ["outer", "inner", "match"]
            .into_iter()
            .map(|tag| (tag.to_string(), Style::new()))
            .collect()
    }

    fn plain_render(input: &str) -> String {
        BBParser::new(tag_styles(), TagTransform::Remove)
            .unknown_behavior(UnknownTagBehavior::Strip)
            .parse(input)
    }

    fn assert_balanced(input: &str) {
        let parser = BBParser::new(tag_styles(), TagTransform::Keep);
        assert!(parser.validate(input).is_ok(), "unbalanced output: {input}");
    }

    fn plain_cut(
        plain: &str,
        max_width: usize,
        at: TruncateAt,
        policy: &WidthCalculator,
    ) -> String {
        match at {
            TruncateAt::End => truncate_end_with_policy(plain, max_width, "…", policy),
            TruncateAt::Start => truncate_start_with_policy(plain, max_width, "…", policy),
            TruncateAt::Middle => truncate_middle_with_policy(plain, max_width, "…", policy),
        }
    }

    proptest! {
        #[test]
        fn a_fitting_prefix_or_suffix_is_the_longest_run_of_whole_graphemes(
            text in sequence_text(40),
            budget in 0usize..30,
            policy in any_policy(),
        ) {
            let mut prefix = 0;
            for (offset, glyph) in text.grapheme_indices(true) {
                let end = offset + glyph.len();
                if policy.text_width(&text[..end]) > budget {
                    break;
                }
                prefix = end;
            }
            prop_assert_eq!(policy.prefix_bytes(&text, budget), prefix);

            let mut suffix = 0;
            for (offset, _) in text.grapheme_indices(true).rev() {
                if policy.text_width(&text[offset..]) > budget {
                    break;
                }
                suffix = text.len() - offset;
            }
            prop_assert_eq!(policy.suffix_bytes(&text, budget), suffix);
        }

        #[test]
        fn plain_truncation_fits_and_keeps_whole_graphemes(
            text in sequence_text(40),
            max_width in 0usize..30,
            policy in any_policy(),
        ) {
            for at in CUTS {
                let cut = plain_cut(&text, max_width, at, &policy);
                if policy.text_width(&text) <= max_width {
                    prop_assert_eq!(&cut, &text);
                    continue;
                }
                prop_assert!(policy.text_width(&cut) <= max_width);
                let (head, tail) = cut.split_once('…').unwrap_or((&cut, ""));
                prop_assert!(text.starts_with(head) && text.ends_with(tail));
                let boundaries: Vec<usize> = text
                    .grapheme_indices(true)
                    .map(|(offset, _)| offset)
                    .chain([text.len()])
                    .collect();
                prop_assert!(boundaries.contains(&head.len()));
                prop_assert!(boundaries.contains(&(text.len() - tail.len())));
            }
        }

        #[test]
        fn tagged_truncation_is_balanced_bounded_and_matches_plain_text(
            input in tagged_text(),
            max_width in 0usize..30,
            policy in any_policy(),
        ) {
            let plain = plain_render(&input);
            for at in CUTS {
                let result = policy.truncate_visible(&input, max_width, "…", at);
                prop_assert!(policy.visible_width(&result) <= max_width);
                assert_balanced(&result);
                prop_assert_eq!(plain_render(&result), plain_cut(&plain, max_width, at, &policy));
            }
        }

        #[test]
        fn ansi_compatible_tagged_truncation_matches_plain_text(
            tagged in tagged_text(),
            (open, close) in ansi_pair(),
            max_width in 0usize..30,
            policy in any_policy(),
        ) {
            let input = format!("{open}{tagged}{close}");
            let plain = plain_render(&tagged);
            for at in CUTS {
                let result = policy.truncate_visible(&input, max_width, "…", at);
                prop_assert!(policy.visible_width(&result) <= max_width);
                assert_balanced(&result);
                let plain_result = plain_render(&result);
                prop_assert_eq!(
                    strip_escapes(&plain_result),
                    plain_cut(&plain, max_width, at, &policy)
                );
            }
        }

        #[test]
        fn unstyled_text_is_cut_the_same_with_or_without_tag_parsing(
            input in sequence_text(40),
            max_width in 0usize..30,
            policy in any_policy(),
        ) {
            for at in CUTS {
                prop_assert_eq!(
                    policy.truncate_visible(&input, max_width, "…", at),
                    plain_cut(&input, max_width, at, &policy),
                );
            }
        }
    }
}
