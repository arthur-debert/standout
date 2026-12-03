use crate::WidthCalculator;
use standout_bbparser::StyledText;

pub(crate) fn wrap_visible_indent_with_policy(
    s: &str,
    width: usize,
    indent: usize,
    policy: impl Into<WidthCalculator>,
) -> Vec<String> {
    let styled = StyledText::parse(s);
    let visible = styled.visible_text();
    let offsets: Vec<_> = visible
        .char_indices()
        .map(|(offset, _)| offset)
        .chain(std::iter::once(visible.len()))
        .collect();
    super::wrap::wrap_ranges(&visible, width, indent, policy.into(), |range| {
        let start = offsets.binary_search(&range.start).unwrap();
        let end = offsets.binary_search(&range.end).unwrap();
        styled.select_range(start..end)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabular::visible_width;
    use crate::AmbiguousWidth;
    use console::strip_ansi_codes;

    #[test]
    fn wrapping_honors_graphemes_marker_width_and_tiny_columns() {
        let policy = WidthCalculator::default()
            .with_glyph_widths(crate::GlyphWidths::new(&[("⏲", 2)]).unwrap());
        let source = "a⏲👩‍💻✈️b";
        let expected = ["a…", "⏲…", "👩‍💻…", "✈️b"];
        assert_eq!(
            crate::tabular::wrap_with_policy(source, 3, policy),
            expected
        );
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
        assert_eq!(
            crate::tabular::wrap_with_policy("✈️AB", 2, policy),
            ["✈️", "AB"]
        );
        assert_eq!(
            crate::tabular::wrap_with_policy("✈️A", 1, policy),
            ["…", "A"]
        );
        assert_eq!(
            crate::tabular::wrap_with_policy("日本語", 4, AmbiguousWidth::Wide),
            ["日…", "本語"]
        );
    }

    #[test]
    fn styled_wrap_uses_the_same_ansi_parser_as_measurement() {
        for (open, close) in [("\x1b(0", "\x1b(B"), ("\u{9b}31m", "\u{9b}0m")] {
            let input = format!("{open}[outer]abcdefghij[/outer]{close}");
            assert_eq!(visible_width(&input), 10);

            let lines = wrap_visible_indent_with_policy(&input, 5, 0, AmbiguousWidth::Narrow);
            assert!(lines.iter().all(|line| visible_width(line) <= 5));
            let plain = lines
                .iter()
                .map(|line| strip_ansi_codes(&standout_bbparser::strip_tags(line)).replace('…', ""))
                .collect::<String>();
            assert_eq!(plain, "abcdefghij");
        }
    }
}
