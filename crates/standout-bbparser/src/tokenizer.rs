use crate::ansi::{ansi_units, AnsiUnits};
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Token<'a> {
    Text {
        content: &'a str,
        start: usize,
        end: usize,
    },
    OpenTag {
        name: &'a str,
        start: usize,
        end: usize,
    },
    CloseTag {
        name: &'a str,
        start: usize,
        end: usize,
    },
    InvalidTag {
        content: &'a str,
        start: usize,
        end: usize,
    },
}

// O(N) instead of O(N^2): pre-computes which OpenTag tokens have a matching
// CloseTag.
pub(super) fn compute_valid_tags(tokens: &[Token<'_>]) -> std::collections::HashSet<usize> {
    use std::collections::{HashMap, HashSet};
    let mut valid_indices = HashSet::new();
    let mut open_indices_by_tag: HashMap<&str, Vec<usize>> = HashMap::new();

    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::OpenTag { name, .. } => {
                open_indices_by_tag.entry(name).or_default().push(index);
            }
            Token::CloseTag { name, .. } => {
                if let Some(indices) = open_indices_by_tag.get_mut(name) {
                    if let Some(open_index) = indices.pop() {
                        valid_indices.insert(open_index);
                    }
                }
            }
            _ => {}
        }
    }

    valid_indices
}

// Byte-level scanning is safe here: `\`, `[`, `]` are ASCII and cannot be
// UTF-8 continuation bytes.
fn find_unescaped_bracket(plain: &str) -> Option<usize> {
    let bytes = plain.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && matches!(bytes.get(i + 1), Some(b'[' | b']' | b'\\')) {
            i += 2;
            continue;
        }
        if bytes[i] == b'[' {
            return Some(i);
        }
        i += 1;
    }
    None
}

pub(super) fn unescape(s: &str) -> std::borrow::Cow<'_, str> {
    let bytes = s.as_bytes();
    let has_escape = bytes
        .windows(2)
        .any(|w| w[0] == b'\\' && matches!(w[1], b'[' | b']' | b'\\'));
    if !has_escape {
        return std::borrow::Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    for unit in ansi_units(s) {
        if unit.is_escape {
            out.push_str(unit.text);
            continue;
        }
        let mut chars = unit.text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(&next) = chars.peek() {
                    if matches!(next, '[' | ']' | '\\') {
                        out.push(next);
                        chars.next();
                        continue;
                    }
                }
            }
            out.push(c);
        }
    }
    std::borrow::Cow::Owned(out)
}

// `plain` is the run of text between escape sequences that `pos` is in. Tags
// are read inside one run, so an escape sequence is never taken for markup.
pub(super) struct Tokenizer<'a> {
    input: &'a str,
    pos: usize,
    units: AnsiUnits<'a>,
    plain: Range<usize>,
}

impl<'a> Tokenizer<'a> {
    pub(super) fn new(input: &'a str) -> Self {
        Self {
            input,
            pos: 0,
            units: ansi_units(input),
            plain: 0..0,
        }
    }

    fn next_open_bracket(&mut self) -> Option<usize> {
        loop {
            let from = self.pos.max(self.plain.start);
            if let Some(found) = find_unescaped_bracket(&self.input[from..self.plain.end]) {
                return Some(from + found);
            }
            let unit = self.units.find(|unit| !unit.is_escape)?;
            self.plain = unit.offset..unit.offset + unit.text.len();
        }
    }

    fn text(&mut self, end: usize) -> Token<'a> {
        let start = std::mem::replace(&mut self.pos, end);
        Token::Text {
            content: &self.input[start..end],
            start,
            end,
        }
    }
}

pub fn is_valid_tag_name(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };

    if !first.is_ascii_lowercase() && first != '_' {
        return false;
    }

    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

impl<'a> Iterator for Tokenizer<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.input.len() {
            return None;
        }
        let start = self.pos;
        match self.next_open_bracket() {
            None => return Some(self.text(self.input.len())),
            Some(bracket) if bracket > start => return Some(self.text(bracket)),
            Some(_) => {}
        }
        let Some(close) = self.input[start..self.plain.end].find(']') else {
            return Some(self.text(self.plain.end));
        };
        let end = start + close + 1;
        let content = &self.input[start + 1..end - 1];
        self.pos = end;
        Some(match content.strip_prefix('/') {
            Some(name) if is_valid_tag_name(name) => Token::CloseTag { name, start, end },
            None if is_valid_tag_name(content) => Token::OpenTag {
                name: content,
                start,
                end,
            },
            _ => Token::InvalidTag {
                content: &self.input[start..end],
                start,
                end,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    mod tag_names {
        use super::*;

        #[test]
        fn valid_simple_names() {
            assert!(is_valid_tag_name("bold"));
            assert!(is_valid_tag_name("red"));
            assert!(is_valid_tag_name("a"));
        }

        #[test]
        fn valid_with_underscore() {
            assert!(is_valid_tag_name("my_style"));
            assert!(is_valid_tag_name("_private"));
            assert!(is_valid_tag_name("a_b_c"));
        }

        #[test]
        fn valid_with_hyphen() {
            assert!(is_valid_tag_name("my-style"));
            assert!(is_valid_tag_name("font-bold"));
            assert!(is_valid_tag_name("a-b-c"));
        }

        #[test]
        fn valid_with_numbers() {
            assert!(is_valid_tag_name("h1"));
            assert!(is_valid_tag_name("col2"));
            assert!(is_valid_tag_name("style123"));
        }

        #[test]
        fn invalid_starts_with_digit() {
            assert!(!is_valid_tag_name("1style"));
            assert!(!is_valid_tag_name("123"));
        }

        #[test]
        fn invalid_starts_with_hyphen() {
            assert!(!is_valid_tag_name("-style"));
            assert!(!is_valid_tag_name("-1"));
        }

        #[test]
        fn invalid_uppercase() {
            assert!(!is_valid_tag_name("Bold"));
            assert!(!is_valid_tag_name("BOLD"));
            assert!(!is_valid_tag_name("myStyle"));
        }

        #[test]
        fn invalid_special_chars() {
            assert!(!is_valid_tag_name("my.style"));
            assert!(!is_valid_tag_name("my@style"));
            assert!(!is_valid_tag_name("my style"));
        }

        #[test]
        fn invalid_empty() {
            assert!(!is_valid_tag_name(""));
        }
    }
    mod tokenizer {
        use super::*;

        #[test]
        fn tokenize_plain_text() {
            let tokens: Vec<_> = Tokenizer::new("hello world").collect();
            assert_eq!(
                tokens,
                vec![Token::Text {
                    content: "hello world",
                    start: 0,
                    end: 11
                }]
            );
        }

        #[test]
        fn tokenize_single_tag() {
            let tokens: Vec<_> = Tokenizer::new("[bold]hello[/bold]").collect();
            assert_eq!(
                tokens,
                vec![
                    Token::OpenTag {
                        name: "bold",
                        start: 0,
                        end: 6
                    },
                    Token::Text {
                        content: "hello",
                        start: 6,
                        end: 11
                    },
                    Token::CloseTag {
                        name: "bold",
                        start: 11,
                        end: 18
                    },
                ]
            );
        }

        #[test]
        fn tokenize_nested_tags() {
            let tokens: Vec<_> = Tokenizer::new("[a][b]x[/b][/a]").collect();
            assert_eq!(
                tokens,
                vec![
                    Token::OpenTag {
                        name: "a",
                        start: 0,
                        end: 3
                    },
                    Token::OpenTag {
                        name: "b",
                        start: 3,
                        end: 6
                    },
                    Token::Text {
                        content: "x",
                        start: 6,
                        end: 7
                    },
                    Token::CloseTag {
                        name: "b",
                        start: 7,
                        end: 11
                    },
                    Token::CloseTag {
                        name: "a",
                        start: 11,
                        end: 15
                    },
                ]
            );
        }

        #[test]
        fn tokenize_invalid_tag() {
            let tokens: Vec<_> = Tokenizer::new("[123]text[/123]").collect();
            assert_eq!(
                tokens,
                vec![
                    Token::InvalidTag {
                        content: "[123]",
                        start: 0,
                        end: 5
                    },
                    Token::Text {
                        content: "text",
                        start: 5,
                        end: 9
                    },
                    Token::InvalidTag {
                        content: "[/123]",
                        start: 9,
                        end: 15
                    },
                ]
            );
        }

        #[test]
        fn tokenize_mixed() {
            let tokens: Vec<_> = Tokenizer::new("a[b]c[/b]d").collect();
            assert_eq!(
                tokens,
                vec![
                    Token::Text {
                        content: "a",
                        start: 0,
                        end: 1
                    },
                    Token::OpenTag {
                        name: "b",
                        start: 1,
                        end: 4
                    },
                    Token::Text {
                        content: "c",
                        start: 4,
                        end: 5
                    },
                    Token::CloseTag {
                        name: "b",
                        start: 5,
                        end: 9
                    },
                    Token::Text {
                        content: "d",
                        start: 9,
                        end: 10
                    },
                ]
            );
        }
    }
}
