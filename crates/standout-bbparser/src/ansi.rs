//! Reading text in ANSI units, and closing the state a cut leaves open.
//!
//! Escape sequences occupy no terminal columns, so every operation that
//! measures, escapes or cuts styled text splits the text into sequences and the
//! plain runs between them, and most also need the byte offset each unit starts
//! at. `ansi_units` is that split, and it is meant to be the only one; a
//! hand-written walk anywhere else in the workspace fails the ownership test in
//! `standout`.
//!
//! An operation that *cuts* needs one thing more: the sequence closing what the
//! discarded remainder would have closed. `AnsiBalance` is that rule. Only SGR
//! sequences carry styling — `ESC [ … m` and the C1 `CSI … m` — and their
//! parameters apply in the order written, each opening or closing one attribute
//! group. So a targeted reset (`22`, `23`, `24`, `39`, `49`, …) closes only its
//! own group, `ESC [ 31 ; 0 m` ends closed, and the extended-colour forms
//! `38`/`48`/`58` swallow the parameters spelling the colour out so their zero
//! channels are not read as resets. Whatever is left open closes with one
//! `ESC [ 0 m`.
//!
//! Control strings are units too: OSC, DCS, SOS, PM and APC run from their
//! introducer to the string terminator (OSC also to BEL), and one with no
//! terminator, or with a control character in its body, is plain text. An OSC 8
//! hyperlink is the one string that carries state, so a cut inside a link
//! closes the link as well.
//!
//! Walking and balancing live together because separating them is what leaks
//! colour: a caller walking the text itself has to remember the rule, and one
//! that forgets emits an opener with no reset, dyeing every later line of
//! terminal output.

use console::AnsiCodeIterator;
use std::borrow::Cow;
use std::ops::Range;

const ANSI_RESET: &str = "\u{1b}[0m";
const LINK_CLOSE: &str = "\u{1b}]8;;\u{1b}\\";
const LINK_CLOSE_AND_RESET: &str = "\u{1b}]8;;\u{1b}\\\u{1b}[0m";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnsiUnit<'a> {
    pub text: &'a str,
    pub offset: usize,
    pub is_escape: bool,
}

pub struct AnsiUnits<'a> {
    source: &'a str,
    offset: usize,
    found: Option<Range<usize>>,
}

pub fn ansi_units(source: &str) -> AnsiUnits<'_> {
    AnsiUnits {
        source,
        offset: 0,
        found: None,
    }
}

impl<'a> Iterator for AnsiUnits<'a> {
    type Item = AnsiUnit<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let escape = match self.found.take() {
            Some(escape) => escape,
            None if self.offset == self.source.len() => return None,
            None => next_escape(self.source, self.offset),
        };
        let is_escape = escape.start == self.offset;
        let unit = if is_escape {
            escape
        } else {
            let plain = self.offset..escape.start;
            self.found = Some(escape).filter(|escape| !escape.is_empty());
            plain
        };
        self.offset = unit.end;
        Some(AnsiUnit {
            text: &self.source[unit.clone()],
            offset: unit.start,
            is_escape,
        })
    }
}

pub fn strip_escapes(source: &str) -> Cow<'_, str> {
    let mut units = ansi_units(source).peekable();
    match units.peek() {
        None => return Cow::Borrowed(""),
        Some(unit) if !unit.is_escape && unit.text.len() == source.len() => {
            return Cow::Borrowed(source)
        }
        Some(_) => {}
    }
    Cow::Owned(
        units
            .filter(|unit| !unit.is_escape)
            .map(|unit| unit.text)
            .collect(),
    )
}

fn next_escape(source: &str, mut from: usize) -> Range<usize> {
    while let Some(start) = next_introducer(source, from) {
        if let Some(len) = escape_len(&source[start..]) {
            return start..start + len;
        }
        from = start + 1;
    }
    source.len()..source.len()
}

// In UTF-8 a C1 control is 0xC2 followed by its own code point.
fn next_introducer(source: &str, from: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    (from..bytes.len()).find(|&at| match bytes[at] {
        0x1b => true,
        0xc2 => matches!(
            bytes.get(at + 1),
            Some(0x90 | 0x98 | 0x9b | 0x9d | 0x9e | 0x9f)
        ),
        _ => false,
    })
}

fn escape_len(text: &str) -> Option<usize> {
    let mut introducer = text.chars();
    let ends_at_bel = match (introducer.next()?, introducer.next()) {
        ('\u{1b}', Some(']')) | ('\u{9d}', _) => true,
        ('\u{1b}', Some('P' | 'X' | '^' | '_'))
        | ('\u{90}' | '\u{98}' | '\u{9e}' | '\u{9f}', _) => false,
        _ => return sequence_len(text),
    };
    // ESC plus a final byte and a lone C1 introducer are both two bytes.
    for (index, character) in text[2..].char_indices() {
        let at = 2 + index;
        match character {
            '\u{7}' if ends_at_bel => return Some(at + 1),
            '\u{9c}' => return Some(at + 2),
            '\u{1b}' if text[at + 1..].starts_with('\\') => return Some(at + 2),
            character if character.is_control() => break,
            _ => {}
        }
    }
    None
}

// No sequence runs past the next introducer, and stopping the matcher there
// keeps it from applying its own, version-dependent, control string rules.
fn sequence_len(text: &str) -> Option<usize> {
    let end = next_introducer(text, 1).unwrap_or(text.len());
    match AnsiCodeIterator::new(&text[..end]).next() {
        Some((escape, true)) => Some(escape.len()),
        _ => None,
    }
}

// The codes are ECMA-48 SGR, plus the 73/74/75 superscript extension.
const GROUP_RESETS: [u16; 16] = [
    10, 22, 23, 24, 25, 27, 28, 29, 39, 49, 50, 54, 55, 59, 65, 75,
];

fn opened_group(code: u16) -> Option<usize> {
    let reset = match code {
        1 | 2 => 22,
        3 | 20 => 23,
        4 | 21 => 24,
        5 | 6 => 25,
        7 => 27,
        8 => 28,
        9 => 29,
        11..=19 => 10,
        26 => 50,
        30..=38 | 90..=97 => 39,
        40..=48 | 100..=107 => 49,
        51 | 52 => 54,
        53 => 55,
        58 => 59,
        60..=64 => 65,
        73 | 74 => 75,
        _ => return None,
    };
    GROUP_RESETS.iter().position(|group| *group == reset)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AnsiBalance {
    open_groups: u32,
    link_open: bool,
}

fn hyperlink_target(escape: &str) -> Option<&str> {
    let body = escape
        .strip_prefix("\u{1b}]")
        .or_else(|| escape.strip_prefix('\u{9d}'))?
        .strip_prefix("8;")?;
    let body = body
        .strip_suffix('\u{7}')
        .or_else(|| body.strip_suffix("\u{1b}\\"))
        .or_else(|| body.strip_suffix('\u{9c}'))?;
    body.split_once(';').map(|(_, target)| target)
}

impl AnsiBalance {
    pub fn observe(&mut self, escape: &str) {
        if let Some(target) = hyperlink_target(escape) {
            self.link_open = !target.is_empty();
            return;
        }
        let Some(parameters) = escape
            .strip_prefix("\u{1b}[")
            .or_else(|| escape.strip_prefix('\u{9b}'))
            .and_then(|rest| rest.strip_suffix('m'))
        else {
            return;
        };

        let mut parameters = parameters.split(';');
        while let Some(parameter) = parameters.next() {
            let (head, is_compound) = match parameter.split_once(':') {
                Some((head, _)) => (head, true),
                None => (parameter, false),
            };
            let Ok(code) = head.trim().parse::<u16>() else {
                if head.trim().is_empty() {
                    self.open_groups = 0;
                }
                continue;
            };

            if !is_compound && matches!(code, 38 | 48 | 58) {
                let channels = match parameters
                    .clone()
                    .next()
                    .and_then(|space| space.parse::<u16>().ok())
                {
                    Some(2) => Some(3),
                    Some(5) => Some(1),
                    _ => None,
                };
                if let Some(channels) = channels {
                    for _ in 0..=channels {
                        parameters.next();
                    }
                }
            }

            if code == 0 {
                self.open_groups = 0;
            } else if let Some(group) = GROUP_RESETS.iter().position(|reset| *reset == code) {
                self.open_groups &= !(1 << group);
            } else if let Some(group) = opened_group(code) {
                self.open_groups |= 1 << group;
            }
        }
    }

    pub fn closing(self) -> &'static str {
        match (self.link_open, self.open_groups != 0) {
            (false, false) => "",
            (false, true) => ANSI_RESET,
            (true, false) => LINK_CLOSE,
            (true, true) => LINK_CLOSE_AND_RESET,
        }
    }
}

pub fn closing_for(text: &str) -> &'static str {
    let mut balance = AnsiBalance::default();
    for unit in ansi_units(text) {
        if unit.is_escape {
            balance.observe(unit.text);
        }
    }
    balance.closing()
}

#[cfg(test)]
mod tests {
    use super::*;
    use console::strip_ansi_codes;

    const CORPUS: &[&str] = &[
        "",
        "plain text",
        "\u{1b}[31mred\u{1b}[0m",
        "before\u{1b}[1;32mgreen\u{1b}[0mafter",
        "\u{1b}[31m",
        "\u{1b}[0m\u{1b}[0m",
        "wide \u{4e2d}\u{6587} \u{1b}[34mblue\u{1b}[0m",
        "escaped \\[not a tag\\] \u{1b}[31mred",
        "\u{1b}[38;2;255;0;0mtruecolor\u{1b}[0m",
    ];

    const CONTROL_STRINGS: &[&str] = &[
        "\u{1b}]0;title\u{7}",
        "\u{1b}]8;;https://example.com\u{1b}\\",
        "\u{1b}]8;id=a;https://example.com/?q=[x]\u{7}",
        "\u{9d}8;;https://example.com\u{9c}",
        "\u{1b}Pq#0;2;0;0;0\u{1b}\\",
        "\u{90}payload\u{9c}",
        "\u{1b}X start of string\u{1b}\\",
        "\u{98}start of string\u{9c}",
        "\u{1b}^private\u{1b}\\",
        "\u{9e}private\u{1b}\\",
        "\u{1b}_Gf=100;payload\u{1b}\\",
        "\u{9f}application\u{1b}\\",
    ];

    #[test]
    fn a_terminated_control_string_is_one_escape_unit() {
        for string in CONTROL_STRINGS {
            let source = format!("ab{string}cd\u{1b}[31m{string}");
            let units: Vec<_> = ansi_units(&source).collect();
            assert_eq!(
                units,
                [
                    AnsiUnit {
                        text: "ab",
                        offset: 0,
                        is_escape: false
                    },
                    AnsiUnit {
                        text: string,
                        offset: 2,
                        is_escape: true
                    },
                    AnsiUnit {
                        text: "cd",
                        offset: 2 + string.len(),
                        is_escape: false
                    },
                    AnsiUnit {
                        text: "\u{1b}[31m",
                        offset: 4 + string.len(),
                        is_escape: true
                    },
                    AnsiUnit {
                        text: string,
                        offset: 9 + string.len(),
                        is_escape: true
                    },
                ],
                "{string:?}"
            );
            assert_eq!(strip_escapes(&source), "abcd");
        }
    }

    #[test]
    fn a_control_string_that_never_ends_cleanly_hides_no_text() {
        for (source, kept) in [
            ("\u{1b}]0;title", "\u{1b}]0;title"),
            ("\u{1b}]0;ti\ntle\u{7} after", "\u{1b}]0;ti\ntle\u{7} after"),
            ("\u{1b}Ppayload\u{7} after", "\u{1b}Ppayload\u{7} after"),
            ("\u{1b}]0;a\u{1b}[31mb\u{7}c", "\u{1b}]0;ab\u{7}c"),
            ("\u{9d}never closed", "\u{9d}never closed"),
            ("\u{1b}]0;a\u{7}\u{1b}]0;b", "\u{1b}]0;b"),
            ("\u{1b}\u{1b}[31mred", "\u{1b}red"),
        ] {
            assert_eq!(strip_escapes(source), kept, "{source:?}");
            let rebuilt: String = ansi_units(source).map(|unit| unit.text).collect();
            assert_eq!(rebuilt, source);
        }
    }

    #[test]
    fn plain_text_between_sequences_is_one_unit() {
        let units: Vec<_> = ansi_units("a\u{1b}]b\u{9d}c\u{1b}[31md").collect();
        assert_eq!(
            units.iter().map(|unit| unit.text).collect::<Vec<_>>(),
            ["a\u{1b}]b\u{9d}c", "\u{1b}[31m", "d"]
        );
        assert!(!units[0].is_escape && units[1].is_escape && !units[2].is_escape);
    }

    #[test]
    fn stripping_text_without_escapes_borrows_it() {
        assert!(matches!(
            strip_escapes("plain [tag] text"),
            Cow::Borrowed(_)
        ));
        assert!(matches!(strip_escapes(""), Cow::Borrowed("")));
        assert_eq!(strip_escapes("\u{1b}[31m"), "");
    }

    #[test]
    fn a_cut_inside_a_hyperlink_closes_the_link() {
        let open = "\u{1b}]8;;https://example.com\u{1b}\\";
        for open in [
            open,
            "\u{1b}]8;id=a;https://example.com\u{7}",
            "\u{9d}8;;https://example.com\u{9c}",
        ] {
            assert_eq!(closing_for(&format!("{open}name")), LINK_CLOSE, "{open:?}");
        }
        assert_eq!(closing_for(&format!("{open}name{LINK_CLOSE}")), "");
        assert_eq!(closing_for(&format!("{open}name\u{1b}]8;;\u{7}")), "");
        assert_eq!(
            closing_for(&format!("\u{1b}[1m{open}name")),
            LINK_CLOSE_AND_RESET
        );
        assert_eq!(
            closing_for(&format!("\u{1b}[1m{open}name{LINK_CLOSE}")),
            ANSI_RESET
        );
        assert_eq!(closing_for(&format!("{open}a\u{1b}[0mb")), LINK_CLOSE);
        assert_eq!(closing_for("\u{1b}]0;title\u{7}text"), "");
    }

    #[test]
    fn closing_for_reads_the_whole_prefix_a_cut_kept() {
        assert_eq!(closing_for(""), "");
        assert_eq!(closing_for("plain"), "");
        assert_eq!(closing_for("\u{1b}[31mred"), ANSI_RESET);
        assert_eq!(closing_for("\u{1b}[31mred\u{1b}[0m"), "");
        assert_eq!(closing_for("\u{1b}[1mbold\u{1b}[22m"), "");
        assert_eq!(closing_for("\u{1b}[1;31mboth\u{1b}[22m"), ANSI_RESET);
        assert_eq!(closing_for("\u{1b}[38;2;255;0;0mtruecolor"), ANSI_RESET);
    }

    #[test]
    fn units_reconstruct_the_source_at_the_offsets_they_report() {
        for source in CORPUS {
            let mut rebuilt = String::new();
            for unit in ansi_units(source) {
                assert_eq!(unit.offset, rebuilt.len(), "{source:?}");
                assert_eq!(
                    &source[unit.offset..unit.offset + unit.text.len()],
                    unit.text
                );
                rebuilt.push_str(unit.text);
            }
            assert_eq!(&rebuilt, source);
        }
    }

    #[test]
    fn dropping_the_escape_units_is_what_strip_ansi_codes_returns() {
        for source in CORPUS {
            let walked: String = ansi_units(source)
                .filter(|unit| !unit.is_escape)
                .map(|unit| unit.text)
                .collect();
            assert_eq!(walked, strip_ansi_codes(source), "{source:?}");
        }
    }

    #[test]
    fn a_sequence_that_leaves_an_attribute_set_opens_and_a_full_reset_closes() {
        let mut balance = AnsiBalance::default();
        assert_eq!(balance.closing(), "");

        for opener in [
            "\u{1b}[31m",
            "\u{1b}[1;32m",
            "\u{1b}[38;2;255;0;0m",
            "\u{1b}[38;5;0m",
            "\u{1b}[38:2::255:0:0m",
            "\u{1b}[1m",
            "\u{9b}31m",
        ] {
            balance = AnsiBalance::default();
            balance.observe(opener);
            assert_eq!(balance.closing(), ANSI_RESET, "{opener:?}");
        }

        for closer in [
            "\u{1b}[0m",
            "\u{1b}[m",
            "\u{1b}[00m",
            "\u{1b}[0;0m",
            "\u{9b}0m",
        ] {
            let mut balance = AnsiBalance::default();
            balance.observe("\u{1b}[31m");
            balance.observe(closer);
            assert_eq!(balance.closing(), "", "{closer:?}");
        }
    }

    #[test]
    fn every_group_opens_on_its_parameter_and_closes_on_its_own_reset() {
        for (opener, closer) in [
            ("\u{1b}[31m", "\u{1b}[39m"),
            ("\u{1b}[38;2;255;0;0m", "\u{1b}[39m"),
            ("\u{1b}[41m", "\u{1b}[49m"),
            ("\u{1b}[1m", "\u{1b}[22m"),
            ("\u{1b}[2m", "\u{1b}[22m"),
            ("\u{1b}[3m", "\u{1b}[23m"),
            ("\u{1b}[4m", "\u{1b}[24m"),
            ("\u{1b}[5m", "\u{1b}[25m"),
            ("\u{1b}[7m", "\u{1b}[27m"),
            ("\u{1b}[8m", "\u{1b}[28m"),
            ("\u{1b}[9m", "\u{1b}[29m"),
            ("\u{1b}[11m", "\u{1b}[10m"),
            ("\u{1b}[26m", "\u{1b}[50m"),
            ("\u{1b}[51m", "\u{1b}[54m"),
            ("\u{1b}[53m", "\u{1b}[55m"),
            ("\u{1b}[58;5;9m", "\u{1b}[59m"),
            ("\u{1b}[60m", "\u{1b}[65m"),
            ("\u{1b}[61m", "\u{1b}[65m"),
            ("\u{1b}[62m", "\u{1b}[65m"),
            ("\u{1b}[63m", "\u{1b}[65m"),
            ("\u{1b}[64m", "\u{1b}[65m"),
            ("\u{1b}[73m", "\u{1b}[75m"),
            ("\u{1b}[74m", "\u{1b}[75m"),
        ] {
            let mut balance = AnsiBalance::default();
            balance.observe(opener);
            assert_eq!(balance.closing(), ANSI_RESET, "{opener:?}");
            balance.observe(closer);
            assert_eq!(balance.closing(), "", "{opener:?} then {closer:?}");

            let mut balance = AnsiBalance::default();
            balance.observe(opener);
            balance.observe(if closer == "\u{1b}[39m" {
                "\u{1b}[49m"
            } else {
                "\u{1b}[39m"
            });
            assert_eq!(balance.closing(), ANSI_RESET, "{opener:?}");
        }

        let mut balance = AnsiBalance::default();
        balance.observe("\u{1b}[1;31m");
        balance.observe("\u{1b}[39m");
        assert_eq!(balance.closing(), ANSI_RESET);
        balance.observe("\u{1b}[22m");
        assert_eq!(balance.closing(), "");
    }

    #[test]
    fn an_extended_colour_swallows_its_channels_and_nothing_else() {
        for sequence in ["\u{1b}[38;0m", "\u{1b}[48;0m", "\u{1b}[58;0m"] {
            let mut balance = AnsiBalance::default();
            balance.observe("\u{1b}[1m");
            balance.observe(sequence);
            assert_eq!(balance.closing(), "", "{sequence:?}");
        }

        let mut balance = AnsiBalance::default();
        balance.observe("\u{1b}[38;2;0;0;0;0m");
        assert_eq!(balance.closing(), "");

        let mut balance = AnsiBalance::default();
        balance.observe("\u{1b}[38;5;0;39m");
        assert_eq!(balance.closing(), "");

        let mut balance = AnsiBalance::default();
        balance.observe("\u{1b}[38;31m");
        balance.observe("\u{1b}[39m");
        assert_eq!(balance.closing(), "");
    }

    #[test]
    fn parameters_apply_in_the_order_they_are_written() {
        let mut balance = AnsiBalance::default();
        balance.observe("\u{1b}[31;0m");
        assert_eq!(balance.closing(), "");

        let mut balance = AnsiBalance::default();
        balance.observe("\u{1b}[0;31m");
        assert_eq!(balance.closing(), ANSI_RESET);

        let mut balance = AnsiBalance::default();
        balance.observe("\u{1b}[39;31m");
        assert_eq!(balance.closing(), ANSI_RESET);
    }

    #[test]
    fn a_non_sgr_sequence_leaves_the_answer_alone() {
        let mut balance = AnsiBalance::default();
        balance.observe("\u{1b}[2J");
        assert_eq!(balance.closing(), "");
        balance.observe("\u{1b}[31m");
        balance.observe("\u{1b}[2J");
        assert_eq!(balance.closing(), ANSI_RESET);
    }
}
