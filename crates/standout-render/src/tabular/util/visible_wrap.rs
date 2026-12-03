use crate::WidthCalculator;
use standout_bbparser::StyledText;

pub(crate) fn wrap_visible_indent_with_policy(
    s: &str,
    width: usize,
    indent: usize,
    policy: &WidthCalculator,
) -> Vec<String> {
    let styled = StyledText::parse(s);
    let visible = styled.visible_text();
    let offsets: Vec<_> = visible
        .char_indices()
        .map(|(offset, _)| offset)
        .chain(std::iter::once(visible.len()))
        .collect();
    // `select_range` keeps the controls touching a fragment; those stranded in
    // discarded whitespace ride on the next fragment, or close the last line.
    let mut carried_from = 0;
    let mut lines = super::wrap::wrap_ranges(&visible, width, indent, policy, |range| {
        let start = offsets.binary_search(&range.start).unwrap();
        let end = offsets.binary_search(&range.end).unwrap();
        let mut fragment = styled.controls_at(carried_from..start);
        fragment.push_str(&styled.select_range(start..end));
        carried_from = end + 1;
        fragment
    });
    if let Some(last) = lines.last_mut() {
        last.push_str(&styled.controls_at(carried_from..styled.visible_len() + 1));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::super::wrap::tests::{any_policy, ink, words};
    use super::*;
    use crate::tabular::{visible_width, wrap_indent_with_policy, wrap_with_policy};
    use crate::{AmbiguousWidth, GlyphWidths};
    use proptest::prelude::*;
    use standout_bbparser::ansi::{ansi_units, strip_escapes};

    #[test]
    fn wrapping_honors_graphemes_marker_width_and_tiny_columns() {
        let policy =
            &WidthCalculator::default().with_glyph_widths(GlyphWidths::new([("⏲", 2)]).unwrap());
        let source = "a⏲👩‍💻✈️b";
        let expected = ["a…", "⏲…", "👩‍💻…", "✈️b"];
        assert_eq!(wrap_with_policy(source, 3, policy), expected);
        let styled = "[outer]a⏲👩[inner]‍💻[/inner]✈️b[/outer]";
        let lines = wrap_visible_indent_with_policy(styled, 3, 0, policy);
        assert_eq!(
            crate::tabular::wrap("ab\x1b[31mcdef\x1b[0m", 3),
            ["ab…", "\x1b[31mcd…", "ef\x1b[0m"]
        );
        assert_eq!(lines[2], "[outer]👩[inner]‍💻[/inner][/outer]…");
        assert_eq!(
            lines
                .iter()
                .map(|s| StyledText::parse(s).visible_text())
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(wrap_with_policy("✈️AB", 2, policy), ["✈️", "AB"]);
        assert_eq!(wrap_with_policy("✈️A", 1, policy), ["…", "A"]);
        assert_eq!(
            wrap_with_policy("日本語", 4, AmbiguousWidth::Wide),
            ["日…", "本語"]
        );
    }

    #[test]
    fn styled_wrap_uses_the_same_ansi_parser_as_measurement() {
        for (open, close) in [("\x1b(0", "\x1b(B"), ("\u{9b}31m", "\u{9b}0m")] {
            let input = format!("{open}[outer]abcdefghij[/outer]{close}");
            assert_eq!(visible_width(&input), 10);

            let lines = wrap_visible_indent_with_policy(&input, 5, 0, &WidthCalculator::default());
            assert!(lines.iter().all(|line| visible_width(line) <= 5));
            assert_eq!(
                ink(&strip_escapes(&standout_bbparser::strip_tags(
                    &lines.concat()
                ))),
                "abcdefghij"
            );
        }
    }

    #[test]
    fn controls_between_words_survive_a_styled_wrap_like_a_plain_one() {
        let policy = &WidthCalculator::default();
        let source = "aa \x1b[31m bb\x1b[0m \x1b[1m";
        let expected = ["aa", "\x1b[31mbb\x1b[0m\x1b[1m"];
        assert_eq!(wrap_with_policy(source, 2, policy), expected);
        assert_eq!(
            wrap_visible_indent_with_policy(source, 2, 0, policy),
            expected
        );
        assert_eq!(
            wrap_visible_indent_with_policy("[b]aa[/b] \x1b[31m [b]bb[/b]\x1b[0m", 2, 0, policy),
            ["[b]aa[/b]", "\x1b[31m[b]bb[/b]\x1b[0m"]
        );
    }

    #[test]
    fn a_wrapped_fragment_spells_its_literal_brackets_escaped() {
        let policy = &WidthCalculator::default();
        let lines = wrap_visible_indent_with_policy("[b]a\\[1] b\\[2][/b] c", 4, 0, policy);
        assert_eq!(lines, ["[b]a\\[1\\][/b]", "[b]b\\[2\\][/b]", "c"]);
        for line in &lines {
            assert!(visible_width(line) <= 4);
        }
    }

    fn tagged(escapes: bool) -> impl Strategy<Value = String> {
        prop::collection::vec(
            (
                words(escapes),
                prop::sample::select(vec![None, Some("outer"), Some("inner")]),
            ),
            1..4,
        )
        .prop_map(|parts| {
            parts
                .into_iter()
                .map(|(text, tag)| match tag {
                    Some(tag) => format!("[{tag}]{text}[/{tag}]"),
                    None => text,
                })
                .collect()
        })
    }

    fn controls(text: &str) -> String {
        ansi_units(text)
            .filter(|unit| unit.is_escape)
            .map(|unit| unit.text)
            .collect()
    }

    proptest! {
        #[test]
        fn a_styled_wrap_breaks_where_its_visible_text_breaks_and_keeps_every_control(
            text in tagged(true),
            width in 1usize..24,
            indent in 0usize..5,
            policy in any_policy(),
        ) {
            let lines = wrap_visible_indent_with_policy(&text, width, indent, &policy);
            let visible = StyledText::parse(&text).visible_text();
            prop_assert_eq!(
                lines
                    .iter()
                    .map(|line| StyledText::parse(line).visible_text())
                    .collect::<Vec<_>>(),
                wrap_indent_with_policy(&visible, width, indent, &policy)
            );
            for line in &lines {
                prop_assert!(policy.visible_width(line) <= width, "{line:?}");
                let mut depth = 0i32;
                StyledText::parse(line).visit(|event| match event {
                    standout_bbparser::StyledTextEvent::OpenTag(_) => depth += 1,
                    standout_bbparser::StyledTextEvent::CloseTag(_) => depth -= 1,
                    _ => {}
                });
                prop_assert_eq!(depth, 0, "{:?}", line);
            }
            if !lines.is_empty() {
                let kept = controls(&lines.concat());
                let mut rest = kept.as_str();
                for unit in ansi_units(&text).filter(|unit| unit.is_escape) {
                    let found = rest.find(unit.text);
                    prop_assert!(found.is_some(), "{:?} lost from {:?}", unit.text, lines);
                    rest = &rest[found.unwrap() + unit.text.len()..];
                }
            }
        }
    }
}
