//! Authoritative terminal text-width calculation.
//!
//! Unicode assigns some characters an "ambiguous" East Asian width. Standout
//! does not infer a locale: applications choose whether those characters occupy
//! one terminal column ([`AmbiguousWidth::Narrow`], the compatibility default)
//! or two ([`AmbiguousWidth::Wide`]).

use console::strip_ansi_codes;
use serde::{Deserialize, Serialize};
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlyphWidths(&'static [(&'static str, u8)]);

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid glyph width for {glyph:?}: {reason}")]
pub struct GlyphWidthError {
    glyph: &'static str,
    reason: &'static str,
}

impl GlyphWidths {
    pub fn new(entries: &'static [(&'static str, u8)]) -> Result<Self, GlyphWidthError> {
        for (index, &(glyph, _)) in entries.iter().enumerate() {
            if glyph.graphemes(true).count() != 1
                || glyph.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                return Err(GlyphWidthError {
                    glyph,
                    reason: "a glyph width requires one non-whitespace printable grapheme",
                });
            }
            if glyph.contains(['\u{fe0e}', '\u{fe0f}']) {
                return Err(GlyphWidthError {
                    glyph,
                    reason: "Unicode determines the width of explicit text and emoji presentations",
                });
            }
            if entries[..index]
                .iter()
                .any(|&(previous, _)| previous == glyph)
            {
                return Err(GlyphWidthError {
                    glyph,
                    reason: "duplicate glyph width",
                });
            }
        }
        Ok(Self(entries))
    }

    fn get(self, glyph: &str) -> Option<usize> {
        self.0
            .iter()
            .find(|&&(key, _)| key == glyph)
            .map(|&(_, width)| usize::from(width))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WidthCalculator {
    policy: AmbiguousWidth,
    glyphs: GlyphWidths,
}

impl From<AmbiguousWidth> for WidthCalculator {
    fn from(policy: AmbiguousWidth) -> Self {
        Self::new(policy)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VisibleTruncateAt {
    End,
    Start,
    Middle,
}

#[derive(Clone, Debug)]
pub(crate) struct RenderWidthSource(Arc<RwLock<(WidthCalculator, Option<usize>)>>);

pub(crate) struct RenderWidthGuard<'a> {
    source: &'a RenderWidthSource,
    previous: (WidthCalculator, Option<usize>),
}

impl Drop for RenderWidthGuard<'_> {
    fn drop(&mut self) {
        *self.source.0.write().unwrap() = self.previous;
    }
}

impl RenderWidthSource {
    pub(crate) fn new(policy: impl Into<WidthCalculator>) -> Self {
        Self(Arc::new(RwLock::new((policy.into(), None))))
    }

    pub(crate) fn calculator(&self) -> WidthCalculator {
        self.0.read().unwrap().0
    }

    pub(crate) fn terminal_width(&self) -> Option<usize> {
        self.0.read().unwrap().1
    }

    pub(crate) fn scoped(
        &self,
        policy: impl Into<WidthCalculator>,
        terminal_width: Option<usize>,
    ) -> RenderWidthGuard<'_> {
        let previous = std::mem::replace(
            &mut *self.0.write().unwrap(),
            (policy.into(), terminal_width),
        );
        RenderWidthGuard {
            source: self,
            previous,
        }
    }
}

impl WidthCalculator {
    pub const fn new(policy: AmbiguousWidth) -> Self {
        Self {
            policy,
            glyphs: GlyphWidths(&[]),
        }
    }

    pub const fn policy(self) -> AmbiguousWidth {
        self.policy
    }

    pub const fn glyph_widths(self) -> GlyphWidths {
        self.glyphs
    }

    pub const fn with_glyph_widths(mut self, glyphs: GlyphWidths) -> Self {
        self.glyphs = glyphs;
        self
    }

    pub fn char_width(self, character: char) -> usize {
        let mut bytes = [0; 4];
        let text = character.encode_utf8(&mut bytes);
        self.glyphs.get(text).unwrap_or_else(|| {
            let narrow = character.width().unwrap_or(0);
            match self.policy {
                AmbiguousWidth::Narrow => narrow,
                AmbiguousWidth::Wide
                    if narrow == 1 && east_asian_width::is_ambiguous(character as u32) =>
                {
                    2
                }
                AmbiguousWidth::Wide => character.width_cjk().unwrap_or(0),
            }
        })
    }

    pub fn text_width(self, text: &str) -> usize {
        let mut remaining = text;
        let mut width = 0;
        if !self.glyphs.0.is_empty() {
            let mut start = 0;
            for (offset, glyph) in text.grapheme_indices(true) {
                if let Some(columns) = self.glyphs.get(glyph) {
                    width += self.unicode_width(&text[start..offset]) + columns;
                    start = offset + glyph.len();
                }
            }
            remaining = &text[start..];
        }
        width + self.unicode_width(remaining)
    }

    fn unicode_width(self, text: &str) -> usize {
        match self.policy {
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

    pub fn display_width(self, text: &str) -> usize {
        self.text_width(&strip_ansi_codes(text))
    }

    pub fn visible_width(self, text: &str) -> usize {
        self.text_width(&StyledText::parse(text).visible_text())
    }

    pub(crate) fn prefix_bytes(self, text: &str, budget: usize) -> usize {
        self.fitting_bytes(text, budget, false)
    }

    pub(crate) fn suffix_bytes(self, text: &str, budget: usize) -> usize {
        self.fitting_bytes(text, budget, true)
    }

    fn fitting_bytes(self, text: &str, budget: usize, suffix: bool) -> usize {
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

    pub(crate) fn truncate_visible(
        self,
        text: &str,
        max_width: usize,
        marker: &str,
        at: VisibleTruncateAt,
    ) -> String {
        self.truncate(text, max_width, marker, at, StyledText::parse)
    }

    pub(crate) fn truncate<'a>(
        self,
        text: &'a str,
        max_width: usize,
        marker: &'a str,
        at: VisibleTruncateAt,
        parse: fn(&'a str) -> StyledText<'a>,
    ) -> String {
        let styled = parse(text);
        let visible = styled.visible_text();
        if self.text_width(&visible) <= max_width {
            return text.to_owned();
        }
        let marker_text = parse(marker);
        let visible_marker = marker_text.visible_text();
        let marker_width = self.text_width(&visible_marker);
        if max_width == marker_width {
            return marker.to_owned();
        }
        if max_width < marker_width {
            let end = self.prefix_bytes(&visible_marker, max_width);
            return marker_text.select_range(0..visible_marker[..end].chars().count());
        }
        let available = max_width - marker_width;
        let (left, right) = match at {
            VisibleTruncateAt::Start => (0, available),
            VisibleTruncateAt::End => (available, 0),
            VisibleTruncateAt::Middle => (available / 2, available.div_ceil(2)),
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
    use console::{strip_ansi_codes, Style};
    use proptest::prelude::*;
    use standout_bbparser::{BBParser, TagTransform, UnknownTagBehavior};
    use std::collections::HashMap;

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
    fn visible_width_ignores_ansi_and_style_tags() {
        let wide = WidthCalculator::new(AmbiguousWidth::Wide);
        assert_eq!(wide.visible_width("\x1b[31m[status]↦≈Δ[/status]\x1b[0m"), 5);
    }

    #[test]
    fn truncation_preserves_nested_semantic_styles() {
        let calculator = WidthCalculator::new(AmbiguousWidth::Narrow);
        let input = "[outer]ab[inner]cdef[/inner]ghij[/outer]";

        assert_eq!(
            calculator.truncate_visible(input, 6, "…", VisibleTruncateAt::End),
            "[outer]ab[inner]cde[/inner][/outer]…"
        );
        assert_eq!(
            calculator.truncate_visible(input, 6, "…", VisibleTruncateAt::Start),
            "…[outer][inner]f[/inner]ghij[/outer]"
        );
        assert_eq!(
            calculator.truncate_visible(input, 6, "…", VisibleTruncateAt::Middle),
            "[outer]ab[/outer]…[outer]hij[/outer]"
        );
    }

    #[test]
    fn visible_sequences_have_the_width_of_their_complete_text() {
        for policy in [AmbiguousWidth::Narrow, AmbiguousWidth::Wide] {
            let calculator = WidthCalculator::new(policy);
            for (plain, tagged) in [
                ("⌚\u{fe0e}", "[outer]⌚[/outer]\u{fe0e}"),
                ("✈️", "✈[inner]\u{fe0f}[/inner]"),
                ("👩‍💻", "👩\x1b[31m‍💻\x1b[0m"),
                ("🇧🇷", "[outer]🇧[/outer]🇷"),
                ("لا", "[outer]ل[/outer]ا"),
                ("e\u{301}", "e[inner]\u{301}[/inner]"),
            ] {
                let expected = match policy {
                    AmbiguousWidth::Narrow => UnicodeWidthStr::width(plain),
                    AmbiguousWidth::Wide => UnicodeWidthStr::width_cjk(plain),
                };
                assert_eq!(calculator.text_width(plain), expected);
                assert_eq!(calculator.visible_width(tagged), expected);
            }
        }
    }

    #[test]
    fn all_cuts_retain_complete_graphemes_and_balanced_styles() {
        let calculator = WidthCalculator::default();
        let styled = "[outer]a👩[inner]‍💻[/inner]✈️z[/outer]";
        for (at, expected) in [
            (
                VisibleTruncateAt::End,
                "[outer]a👩[inner]‍💻[/inner][/outer]…",
            ),
            (VisibleTruncateAt::Start, "…[outer]✈️z[/outer]"),
            (
                VisibleTruncateAt::Middle,
                "[outer]a[/outer]…[outer]z[/outer]",
            ),
        ] {
            assert_eq!(calculator.truncate_visible(styled, 4, "…", at), expected);
        }
        assert_eq!(
            calculator.truncate_visible(styled, 1, "[outer]✈️[/outer]", VisibleTruncateAt::End),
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
    fn glyph_overrides_match_only_complete_presentations() {
        let overrides = GlyphWidths::new(&[("⏲", 2), ("👩‍💻", 1)]).unwrap();
        let calculator = WidthCalculator::default().with_glyph_widths(overrides);
        for (s, width) in [("⏲", 2), ("⏲︎", 1), ("⏲️", 2), ("👩‍💻", 1), ("لا⏲لا", 4)]
        {
            assert_eq!(calculator.text_width(s), width);
            assert_eq!(
                calculator.visible_width(&format!("[outer]{s}[/outer]")),
                width
            );
        }
        assert_eq!(WidthCalculator::default().text_width("⏲"), 1);
        assert!(GlyphWidths::new(&[("⏲️", 1)]).is_err());
        assert!(GlyphWidths::new(&[("a", 1), ("a", 2)]).is_err());
        assert!(GlyphWidths::new(&[("ab", 2)]).is_err());
    }

    fn tagged_text() -> impl Strategy<Value = String> {
        let leaf = "[a-zA-Z0-9 Δ≈日本]{0,12}".prop_map(|text| text);
        leaf.prop_recursive(4, 64, 4, |inner| {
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

    fn ansi_pair() -> impl Strategy<Value = (&'static str, &'static str)> {
        prop::sample::select(vec![
            ("\x1b[31m", "\x1b[0m"),
            ("\x1b(0", "\x1b(B"),
            ("\x1b)0", "\x1b)B"),
            ("\u{9b}31m", "\u{9b}0m"),
        ])
    }

    fn plain_render(input: &str) -> String {
        let styles = ["outer", "inner", "match"]
            .into_iter()
            .map(|tag| (tag.to_string(), Style::new()))
            .collect::<HashMap<_, _>>();
        BBParser::new(styles, TagTransform::Remove)
            .unknown_behavior(UnknownTagBehavior::Strip)
            .parse(input)
    }

    fn assert_balanced(input: &str) {
        let styles = ["outer", "inner", "match"]
            .into_iter()
            .map(|tag| (tag.to_string(), Style::new()))
            .collect::<HashMap<_, _>>();
        let parser = BBParser::new(styles, TagTransform::Keep);
        assert!(parser.validate(input).is_ok(), "unbalanced output: {input}");
    }

    proptest! {
        #[test]
        fn tagged_truncation_is_balanced_bounded_and_matches_plain_text(
            input in tagged_text(),
            max_width in 0usize..30,
        ) {
            let calculator = WidthCalculator::new(AmbiguousWidth::Narrow);
            let plain = plain_render(&input);
            for at in [
                VisibleTruncateAt::End,
                VisibleTruncateAt::Start,
                VisibleTruncateAt::Middle,
            ] {
                let result = calculator.truncate_visible(&input, max_width, "…", at);
                let expected = match at {
                    VisibleTruncateAt::End => truncate_end_with_policy(
                        &plain, max_width, "…", AmbiguousWidth::Narrow,
                    ),
                    VisibleTruncateAt::Start => truncate_start_with_policy(
                        &plain, max_width, "…", AmbiguousWidth::Narrow,
                    ),
                    VisibleTruncateAt::Middle => truncate_middle_with_policy(
                        &plain, max_width, "…", AmbiguousWidth::Narrow,
                    ),
                };

                prop_assert!(calculator.visible_width(&result) <= max_width);
                assert_balanced(&result);
                prop_assert_eq!(plain_render(&result), expected);
            }
        }

        #[test]
        fn ansi_compatible_tagged_truncation_matches_plain_text(
            tagged in tagged_text(),
            (open, close) in ansi_pair(),
            max_width in 0usize..30,
        ) {
            let input = format!("{open}{tagged}{close}");
            let calculator = WidthCalculator::new(AmbiguousWidth::Narrow);
            let plain = plain_render(&tagged);
            for at in [
                VisibleTruncateAt::End,
                VisibleTruncateAt::Start,
                VisibleTruncateAt::Middle,
            ] {
                let result = calculator.truncate_visible(&input, max_width, "…", at);
                let expected = match at {
                    VisibleTruncateAt::End => truncate_end_with_policy(
                        &plain, max_width, "…", AmbiguousWidth::Narrow,
                    ),
                    VisibleTruncateAt::Start => truncate_start_with_policy(
                        &plain, max_width, "…", AmbiguousWidth::Narrow,
                    ),
                    VisibleTruncateAt::Middle => truncate_middle_with_policy(
                        &plain, max_width, "…", AmbiguousWidth::Narrow,
                    ),
                };

                prop_assert!(calculator.visible_width(&result) <= max_width);
                assert_balanced(&result);
                let plain_result = plain_render(&result);
                prop_assert_eq!(strip_ansi_codes(&plain_result), expected);
            }
        }

        #[test]
        fn unstyled_inputs_keep_existing_unicode_truncation_semantics(
            input in "[a-zA-Z0-9 Δ≈日本]{0,40}",
            max_width in 0usize..30,
        ) {
            let calculator = WidthCalculator::new(AmbiguousWidth::Narrow);
            prop_assert_eq!(
                calculator.truncate_visible(&input, max_width, "…", VisibleTruncateAt::End),
                truncate_end_with_policy(&input, max_width, "…", AmbiguousWidth::Narrow),
            );
            prop_assert_eq!(
                calculator.truncate_visible(&input, max_width, "…", VisibleTruncateAt::Start),
                truncate_start_with_policy(&input, max_width, "…", AmbiguousWidth::Narrow),
            );
            prop_assert_eq!(
                calculator.truncate_visible(&input, max_width, "…", VisibleTruncateAt::Middle),
                truncate_middle_with_policy(&input, max_width, "…", AmbiguousWidth::Narrow),
            );
        }
    }
}
