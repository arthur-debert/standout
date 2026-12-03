use crate::width::VisibleTruncateAt;
use crate::AmbiguousWidth;
use standout_bbparser::StyledText;

pub(crate) fn truncate_visible_end_with_policy(
    s: &str,
    max_width: usize,
    ellipsis: &str,
    policy: impl Into<crate::WidthCalculator>,
) -> String {
    policy
        .into()
        .truncate_visible(s, max_width, ellipsis, VisibleTruncateAt::End)
}

pub(crate) fn truncate_visible_start_with_policy(
    s: &str,
    max_width: usize,
    ellipsis: &str,
    policy: impl Into<crate::WidthCalculator>,
) -> String {
    policy
        .into()
        .truncate_visible(s, max_width, ellipsis, VisibleTruncateAt::Start)
}

pub(crate) fn truncate_visible_middle_with_policy(
    s: &str,
    max_width: usize,
    ellipsis: &str,
    policy: impl Into<crate::WidthCalculator>,
) -> String {
    policy
        .into()
        .truncate_visible(s, max_width, ellipsis, VisibleTruncateAt::Middle)
}

pub fn truncate_end(s: &str, max_width: usize, ellipsis: &str) -> String {
    truncate_end_with_policy(s, max_width, ellipsis, AmbiguousWidth::Narrow)
}

pub fn truncate_end_with_policy(
    s: &str,
    max_width: usize,
    ellipsis: &str,
    policy: impl Into<crate::WidthCalculator>,
) -> String {
    policy.into().truncate(
        s,
        max_width,
        ellipsis,
        VisibleTruncateAt::End,
        StyledText::from_ansi,
    )
}

pub fn truncate_start(s: &str, max_width: usize, ellipsis: &str) -> String {
    truncate_start_with_policy(s, max_width, ellipsis, AmbiguousWidth::Narrow)
}

pub fn truncate_start_with_policy(
    s: &str,
    max_width: usize,
    ellipsis: &str,
    policy: impl Into<crate::WidthCalculator>,
) -> String {
    policy.into().truncate(
        s,
        max_width,
        ellipsis,
        VisibleTruncateAt::Start,
        StyledText::from_ansi,
    )
}

pub fn truncate_middle(s: &str, max_width: usize, ellipsis: &str) -> String {
    truncate_middle_with_policy(s, max_width, ellipsis, AmbiguousWidth::Narrow)
}

pub fn truncate_middle_with_policy(
    s: &str,
    max_width: usize,
    ellipsis: &str,
    policy: impl Into<crate::WidthCalculator>,
) -> String {
    policy.into().truncate(
        s,
        max_width,
        ellipsis,
        VisibleTruncateAt::Middle,
        StyledText::from_ansi,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabular::display_width;

    #[test]
    fn truncating_a_styled_value_closes_the_colour_it_cut() {
        let styled = "\u{1b}[31mabcdefghijklmno\u{1b}[0m";

        assert_eq!(truncate_end(styled, 6, "…"), "\u{1b}[31mabcde\u{1b}[0m…");
        assert_eq!(
            truncate_middle(styled, 8, "…"),
            "\u{1b}[31mabc\u{1b}[0m…lmno\u{1b}[0m"
        );
        assert_eq!(truncate_end(styled, 20, "…"), styled);
        assert_eq!(
            truncate_end("\u{1b}[31mred\u{1b}[0m ok", 5, "…"),
            "\u{1b}[31mred\u{1b}[0m …"
        );
        assert_eq!(truncate_end("abcdefgh", 5, "…"), "abcd…");
    }

    #[test]
    fn truncate_end_no_truncation() {
        assert_eq!(truncate_end("hello", 10, "…"), "hello");
        assert_eq!(truncate_end("hello", 5, "…"), "hello");
    }

    #[test]
    fn truncate_end_basic() {
        assert_eq!(truncate_end("hello world", 8, "…"), "hello w…");
        assert_eq!(truncate_end("hello world", 6, "…"), "hello…");
    }

    #[test]
    fn truncate_end_multi_char_ellipsis() {
        assert_eq!(truncate_end("hello world", 8, "..."), "hello...");
    }

    #[test]
    fn truncate_end_exact_fit() {
        assert_eq!(truncate_end("hello", 5, "…"), "hello");
    }

    #[test]
    fn truncate_end_tiny_width() {
        assert_eq!(truncate_end("hello", 1, "…"), "…");
        assert_eq!(truncate_end("hello", 0, "…"), "");
    }

    #[test]
    fn truncate_end_ansi() {
        let styled = "\x1b[31mhello world\x1b[0m";
        let result = truncate_end(styled, 8, "…");
        assert_eq!(display_width(&result), 8);
        assert!(result.contains("\x1b[31m")); // ANSI preserved
    }

    #[test]
    fn truncate_end_cjk() {
        assert_eq!(truncate_end("日本語テスト", 7, "…"), "日本語…"); // 3 chars (6 cols) + ellipsis
    }

    #[test]
    fn truncate_start_no_truncation() {
        assert_eq!(truncate_start("hello", 10, "…"), "hello");
    }

    #[test]
    fn truncate_start_basic() {
        assert_eq!(truncate_start("hello world", 8, "…"), "…o world");
    }

    #[test]
    fn truncate_start_path() {
        assert_eq!(truncate_start("/path/to/file.rs", 12, "…"), "…/to/file.rs");
    }

    #[test]
    fn truncate_start_tiny_width() {
        assert_eq!(truncate_start("hello", 1, "…"), "…");
        assert_eq!(truncate_start("hello", 0, "…"), "");
    }

    #[test]
    fn truncate_middle_no_truncation() {
        assert_eq!(truncate_middle("hello", 10, "…"), "hello");
    }

    #[test]
    fn truncate_middle_basic() {
        assert_eq!(truncate_middle("hello world", 8, "…"), "hel…orld");
    }

    #[test]
    fn truncate_middle_multi_char_ellipsis() {
        assert_eq!(truncate_middle("abcdefghij", 7, "..."), "ab...ij");
    }

    #[test]
    fn truncate_middle_tiny_width() {
        assert_eq!(truncate_middle("hello", 1, "…"), "…");
        assert_eq!(truncate_middle("hello", 0, "…"), "");
    }

    #[test]
    fn truncate_middle_even_split() {
        assert_eq!(truncate_middle("abcdefghij", 6, "…"), "ab…hij");
    }

    #[test]
    fn zero_width_target() {
        assert_eq!(truncate_end("hello", 0, "…"), "");
        assert_eq!(truncate_start("hello", 0, "…"), "");
        assert_eq!(truncate_middle("hello", 0, "…"), "");
    }
}
