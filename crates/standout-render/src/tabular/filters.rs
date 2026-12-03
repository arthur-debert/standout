use minijinja::{Environment, Value};

use super::types::TruncateAt;
use crate::template::presentation::{fragment, markup};
fn stringify(value: &minijinja::Value) -> std::borrow::Cow<'_, str> {
    std::borrow::Cow::Owned(markup(value))
}
use crate::width::RenderWidthSource;
use crate::WidthCalculator;

mod columns;
mod tables;
use tables::register_table_functions;
pub use tables::{
    formatter_from_type, formatter_from_type_with_policy, table_from_type,
    table_from_type_with_policy,
};

pub fn register_tabular_filters(env: &mut Environment<'static>) {
    register_tabular_filters_with_policy(env, crate::AmbiguousWidth::Narrow);
}

pub fn register_tabular_filters_with_policy(
    env: &mut Environment<'static>,
    policy: impl Into<WidthCalculator>,
) {
    register_tabular_filters_with_source(env, RenderWidthSource::new(policy));
}

pub(crate) fn register_tabular_filters_with_source(
    env: &mut Environment<'static>,
    widths: RenderWidthSource,
) {
    let col_policy = widths.clone();
    env.add_filter(
        "col",
        move |value: Value,
              width_val: Value,
              kwargs: minijinja::value::Kwargs|
              -> Result<Value, minijinja::Error> {
            let text = stringify(&value).into_owned();

            let width = if let Some(w) = width_val.as_i64() {
                usize::try_from(w).map_err(|_| {
                    minijinja::Error::new(
                        minijinja::ErrorKind::InvalidOperation,
                        format!("Invalid width: {w}. A width cannot be negative"),
                    )
                })?
            } else if let Some(s) = width_val.as_str() {
                if s == "fill" {
                    kwargs.get::<usize>("width").map_err(|_| {
                        minijinja::Error::new(
                            minijinja::ErrorKind::InvalidOperation,
                            "Using col('fill') requires explicit 'width' argument (e.g. width=80)",
                        )
                    })?
                } else {
                    return Err(minijinja::Error::new(
                        minijinja::ErrorKind::InvalidOperation,
                        format!("Invalid width string: '{}'. Use number or 'fill'", s),
                    ));
                }
            } else {
                return Err(minijinja::Error::new(
                    minijinja::ErrorKind::InvalidOperation,
                    "Width valid must be an integer or 'fill'",
                ));
            };

            let align = kwargs.get::<Option<String>>("align")?.unwrap_or_default();
            let truncate = kwargs
                .get::<Option<String>>("truncate")?
                .unwrap_or_default();
            let ellipsis = kwargs
                .get::<Option<String>>("ellipsis")?
                .unwrap_or_else(|| "…".to_string());

            kwargs.assert_all_used()?;
            let ellipsis = crate::template::presentation::escape_text(&ellipsis);

            Ok(fragment(format_col_with_policy(
                &text,
                width,
                &align,
                &truncate,
                &ellipsis,
                &col_policy.policy(),
            )))
        },
    );

    for (name, align) in [
        ("pad_left", "right"),
        ("pad_right", "left"),
        ("pad_center", "center"),
    ] {
        let pad_policy = widths.clone();
        env.add_filter(name, move |value: Value, width: usize| -> Value {
            let text = stringify(&value);
            fragment(pad_col_visible(&text, width, align, &pad_policy.policy()))
        });
    }

    let truncate_policy = widths.clone();
    env.add_filter(
        "truncate_at",
        move |value: Value,
              width: usize,
              position: Option<String>,
              ellipsis: Option<String>|
              -> Value {
            let text = stringify(&value).into_owned();
            let pos = position.as_deref().unwrap_or("end");
            let ellipsis =
                crate::template::presentation::escape_text(ellipsis.as_deref().unwrap_or("…"));

            fragment(truncate_policy.policy().truncate_visible(
                &text,
                width,
                &ellipsis,
                truncate_position(pos),
            ))
        },
    );

    let display_policy = widths.clone();
    env.add_filter("display_width", move |value: Value| -> usize {
        display_policy.policy().visible_width(&stringify(&value))
    });

    env.add_filter(
        "style_as",
        |value: Value, style: String| -> Result<Value, minijinja::Error> {
            let text = stringify(&value);
            if style.is_empty() {
                return Ok(fragment(text.into_owned()));
            }
            if !standout_bbparser::is_valid_tag_name(&style) {
                return Err(minijinja::Error::new(
                    minijinja::ErrorKind::InvalidOperation,
                    format!(
                        "style_as: `{style}` cannot name a style; a style name is \
                         lowercase ASCII letters, digits, `_` and `-`, starting with \
                         a letter or `_`"
                    ),
                ));
            }
            Ok(fragment(format!("[{}]{}[/{}]", style, text, style)))
        },
    );

    register_table_functions(env, widths);
}

fn truncate_position(name: &str) -> TruncateAt {
    match name {
        "start" => TruncateAt::Start,
        "middle" => TruncateAt::Middle,
        _ => TruncateAt::End,
    }
}

fn format_col_with_policy(
    text: &str,
    width: usize,
    align: &str,
    truncate: &str,
    ellipsis: &str,
    policy: &WidthCalculator,
) -> String {
    if width == 0 {
        return String::new();
    }
    let fitted = policy.truncate_visible(text, width, ellipsis, truncate_position(truncate));
    pad_col_visible(&fitted, width, align, policy)
}

fn pad_col_visible(text: &str, width: usize, align: &str, policy: &WidthCalculator) -> String {
    let padding = width.saturating_sub(policy.visible_width(text));
    match align {
        "right" => format!("{}{}", " ".repeat(padding), text),
        "center" => {
            let left = padding / 2;
            format!("{}{}{}", " ".repeat(left), text, " ".repeat(padding - left))
        }
        _ => format!("{}{}", text, " ".repeat(padding)),
    }
}

#[cfg(test)]
mod tests {

    use minijinja::context;

    use crate::tabular::display_width;
    use crate::tabular::filters::test_data::{setup_env, Item};

    #[test]
    fn every_width_filter_and_table_measures_with_the_render_policy() {
        use crate::template::{MiniJinjaEngine, TemplateEngine};
        use crate::{AmbiguousWidth, GlyphWidths, WidthCalculator};

        let policy = WidthCalculator::new(AmbiguousWidth::Wide)
            .with_glyph_widths(GlyphWidths::new([("⏲", 2)]).unwrap());
        let engine = MiniJinjaEngine::new();
        let table = "{% set t = table([{'width': {'min': 1, 'max': 6}}, {'width': 1}, \
                     {'width': 'fill'}], separator='|', width=10, rows=[['⏲⏲', 'x', '']]) %}\
                     {{ t.row(['⏲⏲', 'x', '']) }}";
        for (template, wide, narrow) in [
            ("{{ '≈≈≈≈' | col(4) }}", "≈…", "≈≈≈≈"),
            ("{{ '≈' | pad_right(3) }}|", "≈ |", "≈  |"),
            ("{{ '≈' | pad_left(3) }}|", " ≈|", "  ≈|"),
            ("{{ '≈' | pad_center(4) }}|", " ≈ |", " ≈  |"),
            ("{{ '≈≈≈≈' | truncate_at(4) }}", "≈…", "≈≈≈≈"),
            ("{{ '≈⏲' | display_width }}", "4", "2"),
            (table, "⏲⏲|x|   ", "⏲⏲|x|     "),
        ] {
            let null = standout_types::RenderData::Null;
            for (policy, expected) in [(&policy, wide), (&WidthCalculator::default(), narrow)] {
                let rendered = engine
                    .render_template_with_render_widths(template, &null, None, policy)
                    .unwrap();
                assert_eq!(rendered, expected, "{template} under {policy:?}");
            }
        }
    }

    #[test]
    fn a_negative_width_is_an_error_not_a_panic() {
        let mut env = setup_env();
        for (name, source) in [
            ("col", "{{ 'a' | col(-1) }}"),
            ("table", "{{ tabular([{'width': -1}]).row(['a']) }}"),
        ] {
            env.add_template(name, source).unwrap();
            let error = env.get_template(name).unwrap().render(context!());
            assert!(
                error.unwrap_err().to_string().contains("negative"),
                "{source}"
            );
        }
    }

    #[test]
    fn filter_col_basic() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | col(10) }}").unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "hello"))
            .unwrap();
        assert_eq!(result, "hello     ");
    }

    #[test]
    fn filter_col_truncate() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | col(8) }}").unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "hello world"))
            .unwrap();
        assert_eq!(result, "hello w…");
    }

    #[test]
    fn filter_col_right_align() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | col(10, align='right') }}")
            .unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "42"))
            .unwrap();
        assert_eq!(result, "        42");
    }

    #[test]
    fn filter_col_center_align() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | col(10, align='center') }}")
            .unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "hi"))
            .unwrap();
        assert_eq!(result, "    hi    ");
    }

    #[test]
    fn filter_col_truncate_middle() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | col(10, truncate='middle') }}")
            .unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "abcdefghijklmno"))
            .unwrap();
        assert_eq!(display_width(&result), 10);
        assert!(result.contains("…"));
    }

    #[test]
    fn filter_col_custom_ellipsis() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | col(10, ellipsis='...') }}")
            .unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "hello world"))
            .unwrap();
        assert!(result.contains("..."));
    }

    #[test]
    fn filter_pad_left() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | pad_left(8) }}")
            .unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "42"))
            .unwrap();
        assert_eq!(result, "      42");
    }

    #[test]
    fn filter_pad_right() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | pad_right(8) }}")
            .unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "hi"))
            .unwrap();
        assert_eq!(result, "hi      ");
    }

    #[test]
    fn filter_pad_center() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | pad_center(8) }}")
            .unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "hi"))
            .unwrap();
        assert_eq!(result, "   hi   ");
    }

    #[test]
    fn filter_truncate_at_end() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | truncate_at(8) }}")
            .unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "hello world"))
            .unwrap();
        assert_eq!(result, "hello w…");
    }

    #[test]
    fn filter_truncate_at_start() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | truncate_at(8, 'start') }}")
            .unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "hello world"))
            .unwrap();
        assert!(result.starts_with("…"));
        assert_eq!(display_width(&result), 8);
    }

    #[test]
    fn filter_truncate_at_middle() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | truncate_at(8, 'middle') }}")
            .unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "hello world"))
            .unwrap();
        assert!(result.contains("…"));
        assert_eq!(display_width(&result), 8);
    }

    #[test]
    fn filter_truncate_at_custom_ellipsis() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | truncate_at(10, 'end', '...') }}")
            .unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "hello world"))
            .unwrap();
        assert!(result.contains("..."));
    }

    #[test]
    fn filter_display_width() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | display_width }}")
            .unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "hello"))
            .unwrap();
        assert_eq!(result, "5");
    }

    #[test]
    fn filter_col_fill_option_b() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | col('fill', width=10) }}")
            .unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "hello"))
            .unwrap();
        assert_eq!(result, "hello     ");
    }

    #[test]
    fn filter_col_fill_missing_width_fails() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | col('fill') }}")
            .unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "hello"));
        assert!(result.is_err());
    }

    #[test]
    fn filter_in_loop() {
        let mut env = setup_env();
        env.add_template("test", r#"{% for item in items %}{{ item.name | col(10) }}  {{ item.value | col(5, align='right') }}
{% endfor %}"#).unwrap();

        let items = vec![
            Item {
                name: "foo",
                value: "1",
            },
            Item {
                name: "bar",
                value: "22",
            },
            Item {
                name: "bazqux",
                value: "333",
            },
        ];

        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(items => items))
            .unwrap();

        let lines: Vec<&str> = result.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("foo       "));
        assert!(lines[1].starts_with("bar       "));
    }

    #[test]
    fn filter_col_no_tags_unchanged() {
        let mut env = setup_env();
        env.add_template("test", "{{ value | col(10) }}").unwrap();
        let result = env
            .get_template("test")
            .unwrap()
            .render(context!(value => "hello"))
            .unwrap();
        assert_eq!(result, "hello     ");
    }
}

#[cfg(test)]
mod styles;

#[cfg(test)]
mod test_data {
    use super::*;
    use serde::Serialize;
    pub(super) fn setup_env() -> Environment<'static> {
        let mut env = crate::template::new_environment();
        register_tabular_filters(&mut env);
        env
    }

    #[derive(Serialize)]
    pub(super) struct Item {
        pub(super) name: &'static str,
        pub(super) value: &'static str,
    }
}
