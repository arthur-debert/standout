use crate::{AmbiguousWidth, WidthCalculator};

pub fn wrap(s: &str, width: usize) -> Vec<String> {
    wrap_with_policy(s, width, AmbiguousWidth::Narrow)
}

pub fn wrap_with_policy(s: &str, width: usize, policy: impl Into<WidthCalculator>) -> Vec<String> {
    wrap_indent_with_policy(s, width, 0, policy)
}

pub fn wrap_indent(s: &str, width: usize, indent: usize) -> Vec<String> {
    wrap_indent_with_policy(s, width, indent, AmbiguousWidth::Narrow)
}

pub fn wrap_indent_with_policy(
    s: &str,
    width: usize,
    indent: usize,
    policy: impl Into<WidthCalculator>,
) -> Vec<String> {
    let policy = policy.into();
    let visible = standout_bbparser::ansi::strip_escapes(s);
    if visible.len() == s.len() {
        return wrap_ranges(s, width, indent, &policy, |range| s[range].to_owned());
    }
    let mut consumed = 0;
    let mut visible_end = 0;
    let mut lines = wrap_ranges(&visible, width, indent, &policy, |range| {
        let start = consumed + raw_offset(&s[consumed..], range.start - visible_end, false);
        let word_end =
            range.end == visible.len() || visible[range.end..].starts_with(char::is_whitespace);
        let end = start + raw_offset(&s[start..], range.len(), word_end);
        let mut fragment = String::new();
        append_controls(&s[consumed..start], &mut fragment);
        fragment.push_str(&s[start..end]);
        consumed = end;
        visible_end = range.end;
        fragment
    });
    if let Some(last) = lines.last_mut() {
        append_controls(&s[consumed..], last);
    }
    lines
}

fn append_controls(source: &str, output: &mut String) {
    for unit in standout_bbparser::ansi::ansi_units(source).filter(|unit| unit.is_escape) {
        output.push_str(unit.text);
    }
}

fn raw_offset(s: &str, mut visible_offset: usize, include_escapes: bool) -> usize {
    for unit in standout_bbparser::ansi::ansi_units(s) {
        if !include_escapes && visible_offset == 0 {
            return unit.offset;
        }
        if !unit.is_escape {
            if visible_offset < unit.text.len() {
                return unit.offset + visible_offset;
            }
            visible_offset -= unit.text.len();
        }
    }
    s.len()
}

pub(super) fn wrap_ranges(
    text: &str,
    width: usize,
    indent: usize,
    policy: &WidthCalculator,
    mut select: impl FnMut(std::ops::Range<usize>) -> String,
) -> Vec<String> {
    use unicode_segmentation::UnicodeSegmentation;
    let mut words = Vec::new();
    let mut start = None;
    for (offset, glyph) in text.grapheme_indices(true) {
        if glyph.chars().all(char::is_whitespace) {
            if let Some(start) = start.take() {
                words.push(start..offset);
            }
        } else {
            start.get_or_insert(offset);
        }
    }
    if let Some(start) = start {
        words.push(start..text.len());
    }
    let (Some(first), Some(last)) = (words.first(), words.last()) else {
        return vec![];
    };
    if width == 0 {
        return vec![];
    }
    let trimmed = first.start..last.end;
    if policy.text_width(&text[trimmed.clone()]) <= width {
        return vec![select(trimmed)];
    }

    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0;
    let marker_width = policy.text_width("…");
    for mut word in words {
        let word_width = policy.text_width(&text[word.clone()]);
        if !line.is_empty() {
            if used + 1 + word_width <= width {
                line.push(' ');
                line.push_str(&select(word));
                used += 1 + word_width;
                continue;
            }
            lines.push(std::mem::take(&mut line));
        }
        while !word.is_empty() {
            let indent = if lines.is_empty() {
                0
            } else {
                indent.min(width - 1)
            };
            let capacity = width - indent;
            let remaining = &text[word.clone()];
            let fitting = policy.prefix_bytes(remaining, capacity);
            if fitting == remaining.len() {
                let remaining_width = policy.text_width(remaining);
                line = " ".repeat(indent) + &select(word.clone());
                used = indent + remaining_width;
                break;
            }
            let marked = match capacity.checked_sub(marker_width) {
                Some(budget) => policy.prefix_bytes(remaining, budget),
                None => 0,
            };
            let count = if marked > 0 { marked } else { fitting };
            if count == 0 {
                if marker_width <= capacity {
                    lines.push(" ".repeat(indent) + "…");
                }
                // An indivisible glyph wider than the column cannot be emitted.
                word.start += remaining.graphemes(true).next().unwrap().len();
                continue;
            }
            let mut part = " ".repeat(indent) + &select(word.start..word.start + count);
            if marked > 0 {
                part.push('…');
            }
            lines.push(part);
            word.start += count;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::tabular::display_width;
    use crate::GlyphWidths;
    use proptest::prelude::*;
    use standout_bbparser::ansi::{ansi_units, strip_escapes};
    use unicode_segmentation::UnicodeSegmentation;

    pub(crate) fn words(escapes: bool) -> impl Strategy<Value = String> {
        let mut alphabet = vec![
            "a",
            "Z",
            "0",
            " ",
            " ",
            " ",
            "\t",
            "Δ",
            "≈",
            "日",
            "本",
            "⌚\u{fe0e}",
            "✈\u{fe0f}",
            "✈",
            "⏲",
            "👩\u{200d}💻",
            "👩",
            "\u{200d}",
            "\u{fe0f}",
            "🇧🇷",
            "🇧",
            "ل",
            "ا",
            "e\u{301}",
            "\u{301}",
        ];
        if escapes {
            alphabet.extend([
                "\x1b[31m",
                "\x1b[0m",
                "\u{9b}1m",
                "\x1b]8;;https://example.com\x1b\\",
                "\x1b]8;;\x1b\\",
            ]);
        }
        prop::collection::vec(prop::sample::select(alphabet), 0..40)
            .prop_map(|fragments| fragments.concat())
    }

    pub(crate) fn any_policy() -> impl Strategy<Value = WidthCalculator> {
        (
            prop::sample::select(vec![AmbiguousWidth::Narrow, AmbiguousWidth::Wide]),
            any::<bool>(),
        )
            .prop_map(|(ambiguous_width, overridden)| {
                let table = if overridden {
                    GlyphWidths::new([("⏲", 2), ("👩‍💻", 1), ("≈", 2)]).unwrap()
                } else {
                    GlyphWidths::default()
                };
                WidthCalculator::new(ambiguous_width).with_glyph_widths(table)
            })
    }

    pub(crate) fn ink(text: &str) -> String {
        text.chars()
            .filter(|c| !c.is_whitespace() && *c != '…')
            .collect()
    }

    fn escapes(text: &str) -> String {
        ansi_units(text)
            .filter(|unit| unit.is_escape)
            .map(|unit| unit.text)
            .collect()
    }

    proptest! {
        #[test]
        fn wrapped_lines_fit_and_lose_only_glyphs_wider_than_the_column(
            text in words(false),
            width in 1usize..24,
            indent in 0usize..30,
            policy in any_policy(),
        ) {
            let lines = wrap_indent_with_policy(&text, width, indent, &policy);
            for line in &lines {
                prop_assert!(policy.text_width(line) <= width, "{line:?}");
            }
            let indent = indent.min(width - 1);
            for line in lines.iter().skip(1) {
                prop_assert!(line.starts_with(&" ".repeat(indent)));
            }
            let capacity = width - indent;
            if text.graphemes(true).all(|glyph| policy.text_width(glyph) <= capacity) {
                prop_assert_eq!(ink(&lines.concat()), ink(&text));
            }
        }

        #[test]
        fn wrapping_escaped_text_wraps_its_visible_text_and_keeps_every_escape(
            text in words(true),
            width in 1usize..24,
            indent in 0usize..5,
            policy in any_policy(),
        ) {
            let lines = wrap_indent_with_policy(&text, width, indent, &policy);
            let visible = wrap_indent_with_policy(&strip_escapes(&text), width, indent, &policy);
            prop_assert_eq!(
                lines.iter().map(|line| strip_escapes(line).into_owned()).collect::<Vec<_>>(),
                visible
            );
            if !lines.is_empty() {
                prop_assert_eq!(escapes(&lines.concat()), escapes(&text));
            }
        }
    }

    #[test]
    fn a_mark_drawn_on_a_space_is_content_not_a_word_break() {
        assert_eq!(wrap("ab \u{301}cd", 20), ["ab \u{301}cd"]);
        assert_eq!(wrap("ab \u{301}cd", 3), ["ab…", " \u{301}cd"]);
        assert_eq!(wrap("ab  \u{301}cd", 3), ["ab", " \u{301}cd"]);
    }

    #[test]
    fn wrapping_a_styled_value_reads_the_same_across_the_line_break() {
        let styled = "\u{1b}[31mabcdefghijklmno\u{1b}[0m";

        assert_eq!(
            wrap(styled, 6),
            ["\u{1b}[31mabcde…", "fghij…", "klmno\u{1b}[0m"]
        );
        assert_eq!(
            wrap_indent(styled, 6, 2),
            ["\u{1b}[31mabcde…", "  fgh…", "  ijk…", "  lmno\u{1b}[0m"]
        );
        assert_eq!(
            wrap("\u{1b}[31malpha beta gamma delta\u{1b}[0m", 11),
            ["\u{1b}[31malpha beta", "gamma delta\u{1b}[0m"]
        );
    }

    #[test]
    fn trimming_and_collapsing_whitespace_keeps_ansi_controls_in_order() {
        let red = "\x1b[31m";
        let reset = "\x1b[0m";
        assert_eq!(
            wrap(&format!("{red}hello {reset}"), 20),
            [format!("{red}hello{reset}")]
        );
        assert_eq!(
            wrap(&format!("{red}  hello{reset}"), 20),
            [format!("{red}hello{reset}")]
        );
        assert_eq!(
            wrap(&format!("hi   {red}  red  {reset}"), 4),
            ["hi".to_owned(), format!("{red}red{reset}")]
        );
        assert_eq!(
            wrap(&format!("{red}red{reset} next"), 4),
            [format!("{red}red{reset}"), "next".to_owned()]
        );
        assert_eq!(wrap_indent("abc def", 3, 3), ["abc", "  d", "  e", "  f"]);
    }

    #[test]
    fn wrap_single_line_fits() {
        assert_eq!(wrap("hello world", 20), vec!["hello world"]);
        assert_eq!(wrap("short", 10), vec!["short"]);
    }

    #[test]
    fn wrap_basic_multiline() {
        assert_eq!(wrap("hello world foo", 11), vec!["hello world", "foo"]);
        assert_eq!(
            wrap("one two three four", 10),
            vec!["one two", "three four"]
        );
    }

    #[test]
    fn wrap_exact_fit() {
        assert_eq!(wrap("hello", 5), vec!["hello"]);
        assert_eq!(wrap("hello world", 11), vec!["hello world"]);
    }

    #[test]
    fn wrap_empty_string() {
        let result: Vec<String> = wrap("", 10);
        assert!(result.is_empty());
    }

    #[test]
    fn wrap_whitespace_only() {
        let result: Vec<String> = wrap("   ", 10);
        assert!(result.is_empty());
    }

    #[test]
    fn wrap_zero_width() {
        let result: Vec<String> = wrap("hello", 0);
        assert!(result.is_empty());
    }

    #[test]
    fn wrap_single_word_per_line() {
        assert_eq!(wrap("a b c d", 1), vec!["a", "b", "c", "d"]);
    }

    #[test]
    fn wrap_long_word_force_break() {
        let result = wrap("supercalifragilistic", 10);
        assert!(result.len() >= 2, "should produce multiple lines");
        for line in &result {
            assert!(display_width(line) <= 10, "line '{}' exceeds width", line);
        }
    }

    #[test]
    fn wrap_preserves_word_boundaries() {
        let result = wrap("hello world test", 10);
        assert_eq!(result[0], "hello");
        assert_eq!(result[1], "world test");
    }

    #[test]
    fn wrap_multiple_spaces_normalized_when_wrapping() {
        let result = wrap("hello    world    foo", 12);
        assert_eq!(result, vec!["hello world", "foo"]);
    }

    #[test]
    fn wrap_indent_basic() {
        let result = wrap_indent("hello world foo bar", 12, 2);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0], "hello world");
        assert!(result[1].starts_with("  ")); // 2-space indent
    }

    #[test]
    fn wrap_indent_no_wrap_needed() {
        assert_eq!(wrap_indent("short", 20, 4), vec!["short"]);
    }

    #[test]
    fn wrap_indent_multiple_lines() {
        let result = wrap_indent("one two three four five six", 10, 2);
        assert!(!result[0].starts_with(' '));
        for line in result.iter().skip(1) {
            assert!(line.starts_with("  "), "continuation should be indented");
        }
    }

    #[test]
    fn wrap_indent_zero_indent() {
        let result = wrap_indent("hello world foo", 11, 0);
        assert_eq!(result, vec!["hello world", "foo"]);
    }

    #[test]
    fn wrap_cjk_characters() {
        let result = wrap("日本語 テスト", 8);
        assert_eq!(result.len(), 2);
        for line in &result {
            assert!(display_width(line) <= 8);
        }
    }
}
