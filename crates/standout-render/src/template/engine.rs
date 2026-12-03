use minijinja::{Environment, Value};

use std::collections::HashMap;
use std::marker::PhantomData;

use crate::error::RenderError;
use crate::template::spelling::{self};
use crate::width::RenderWidthSource;
use crate::{AmbiguousWidth, WidthCalculator};

pub trait TemplateEngine {
    fn render_template(
        &self,
        template: &str,
        data: &standout_types::RenderData,
    ) -> Result<String, RenderError> {
        self.render_template_with_render_widths(template, data, None, &WidthCalculator::default())
    }

    fn render_template_with_render_widths(
        &self,
        template: &str,
        data: &standout_types::RenderData,
        terminal_width: Option<usize>,
        policy: &WidthCalculator,
    ) -> Result<String, RenderError>;

    fn add_template(&mut self, name: &str, source: &str) -> Result<(), RenderError>;

    fn render_named(
        &self,
        name: &str,
        data: &standout_types::RenderData,
    ) -> Result<String, RenderError> {
        self.render_named_with_render_widths(name, data, None, &WidthCalculator::default())
    }

    fn render_named_with_render_widths(
        &self,
        name: &str,
        data: &standout_types::RenderData,
        terminal_width: Option<usize>,
        policy: &WidthCalculator,
    ) -> Result<String, RenderError>;

    fn has_template(&self, name: &str) -> bool;

    fn render_with_context(
        &self,
        template: &str,
        data: &standout_types::RenderData,
        context: HashMap<String, standout_types::RenderData>,
    ) -> Result<String, RenderError> {
        self.render_with_context_and_render_widths(
            template,
            data,
            context,
            None,
            &WidthCalculator::default(),
        )
    }

    fn render_with_context_and_render_widths(
        &self,
        template: &str,
        data: &standout_types::RenderData,
        context: HashMap<String, standout_types::RenderData>,
        terminal_width: Option<usize>,
        policy: &WidthCalculator,
    ) -> Result<String, RenderError>;

    fn supports_includes(&self) -> bool;

    fn supports_filters(&self) -> bool;

    fn supports_control_flow(&self) -> bool;
}

// Not Send/Sync: filter width state is scoped per render without a mutex,
// so a shared engine sent across threads would race it.
pub struct MiniJinjaEngine {
    env: Environment<'static>,
    render_widths: RenderWidthSource,
    _not_threaded: PhantomData<*const ()>,
}

impl MiniJinjaEngine {
    pub fn new() -> Self {
        let mut env = spelling::new_environment();
        let render_widths = RenderWidthSource::new(AmbiguousWidth::Narrow);
        register_filters_with_source(&mut env, render_widths.clone());
        Self {
            env,
            render_widths,
            _not_threaded: PhantomData,
        }
    }

    pub fn add_filter<N, F, Rv, Args>(&mut self, name: N, filter: F)
    where
        N: Into<std::borrow::Cow<'static, str>>,
        F: minijinja::functions::Function<Rv, Args>,
        Rv: minijinja::value::FunctionResult,
        Args: for<'a> minijinja::value::FunctionArgs<'a>,
    {
        self.env.add_filter(name, filter);
    }
}

impl Default for MiniJinjaEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TemplateEngine for MiniJinjaEngine {
    fn render_template_with_render_widths(
        &self,
        template: &str,
        data: &standout_types::RenderData,
        terminal_width: Option<usize>,
        policy: &WidthCalculator,
    ) -> Result<String, RenderError> {
        let _widths = self.render_widths.scoped(policy, terminal_width);
        let value = data.to_template_value();
        Ok(self
            .env
            .render_str(&super::source::prepare(template)?, value)?)
    }

    fn add_template(&mut self, name: &str, source: &str) -> Result<(), RenderError> {
        self.env
            .add_template_owned(name.to_string(), super::source::prepare(source)?)?;
        Ok(())
    }

    fn render_named_with_render_widths(
        &self,
        name: &str,
        data: &standout_types::RenderData,
        terminal_width: Option<usize>,
        policy: &WidthCalculator,
    ) -> Result<String, RenderError> {
        let _widths = self.render_widths.scoped(policy, terminal_width);
        let tmpl = self.env.get_template(name)?;
        let value = data.to_template_value();
        Ok(tmpl.render(value)?)
    }

    fn has_template(&self, name: &str) -> bool {
        self.env.get_template(name).is_ok()
    }

    fn render_with_context_and_render_widths(
        &self,
        template: &str,
        data: &standout_types::RenderData,
        context: HashMap<String, standout_types::RenderData>,
        terminal_width: Option<usize>,
        policy: &WidthCalculator,
    ) -> Result<String, RenderError> {
        let _widths = self.render_widths.scoped(policy, terminal_width);
        let mut combined = HashMap::new();
        for (key, value) in context {
            combined.insert(key, value.to_template_value());
        }

        if let standout_types::RenderData::Object(map) = data {
            for (key, value) in map {
                combined.insert(key.clone(), value.to_template_value());
            }
        }

        Ok(self
            .env
            .render_str(&super::source::prepare(template)?, &combined)?)
    }

    fn supports_includes(&self) -> bool {
        true
    }

    fn supports_filters(&self) -> bool {
        true
    }

    fn supports_control_flow(&self) -> bool {
        true
    }
}

pub fn register_filters(env: &mut Environment<'static>) {
    register_filters_with_policy(env, AmbiguousWidth::Narrow);
}

pub fn register_filters_with_policy(
    env: &mut Environment<'static>,
    policy: impl Into<WidthCalculator>,
) {
    register_filters_with_source(env, RenderWidthSource::new(policy));
}

pub(crate) fn register_filters_with_source(
    env: &mut Environment<'static>,
    widths: RenderWidthSource,
) {
    use minijinja::{Error, ErrorKind};

    spelling::install(env);

    env.add_filter("nl", |value: Value| {
        super::presentation::fragment(format!("{}\n", super::presentation::markup(&value)))
    });

    env.add_filter(
        "style",
        |_value: Value, _name: String| -> Result<String, Error> {
            Err(Error::new(
                ErrorKind::InvalidOperation,
                "The `style()` filter was removed in Standout 1.0. \
                 Use tag syntax instead: [stylename]{{ value }}[/stylename]",
            ))
        },
    );

    crate::tabular::filters::register_tabular_filters_with_source(env, widths);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Serialize;

    #[derive(Serialize)]
    struct TestData {
        name: String,
        count: usize,
    }

    // An inherent method wins over a trait method of the same name, so
    // `Probe::<T>::is_send()` resolves to the trait's `false` exactly when
    // `T: Send` does not hold.
    #[test]
    fn minijinja_engine_is_neither_send_nor_sync() {
        struct Probe<T>(PhantomData<T>);

        trait NotSend {
            fn is_send(&self) -> bool {
                false
            }
        }
        impl<T> NotSend for Probe<T> {}
        impl<T: Send> Probe<T> {
            fn is_send(&self) -> bool {
                true
            }
        }

        trait NotSync {
            fn is_sync(&self) -> bool {
                false
            }
        }
        impl<T> NotSync for Probe<T> {}
        impl<T: Sync> Probe<T> {
            fn is_sync(&self) -> bool {
                true
            }
        }

        assert!(
            Probe::<String>(PhantomData).is_send(),
            "the probe detects a Send type, so a false below means something"
        );
        assert!(Probe::<String>(PhantomData).is_sync());

        assert!(
            !Probe::<MiniJinjaEngine>(PhantomData).is_send(),
            "a shared engine sent across threads would race per-render width state"
        );
        assert!(!Probe::<MiniJinjaEngine>(PhantomData).is_sync());
    }

    #[test]
    fn interpolation_escapes_data_without_a_filter() {
        let engine = MiniJinjaEngine::new();
        let output = engine
            .render_template("{{ body }}", &crate::test_data!({"body": "[severity_map]"}))
            .unwrap();
        assert_eq!(output, r"\[severity_map\]");
    }

    #[test]
    fn test_minijinja_engine_simple() {
        let engine = MiniJinjaEngine::new();
        let data = TestData {
            name: "World".into(),
            count: 42,
        };
        let data_value = standout_types::RenderData::from_serialize(&data).unwrap();
        let output = engine
            .render_template("Hello, {{ name }}!", &data_value)
            .unwrap();
        assert_eq!(output, "Hello, World!");
    }

    #[test]
    fn test_minijinja_engine_with_loop() {
        let engine = MiniJinjaEngine::new();

        #[derive(Serialize)]
        struct ListData {
            items: Vec<String>,
        }

        let data = ListData {
            items: vec!["a".into(), "b".into(), "c".into()],
        };
        let data_value = standout_types::RenderData::from_serialize(&data).unwrap();
        let output = engine
            .render_template(
                "{% for item in items %}{{ item }},{% endfor %}",
                &data_value,
            )
            .unwrap();
        assert_eq!(output, "a,b,c,");
    }

    #[test]
    fn test_minijinja_engine_named_template() {
        let mut engine = MiniJinjaEngine::new();
        engine
            .add_template("greeting", "Hello, {{ name }}!")
            .unwrap();

        let data = TestData {
            name: "World".into(),
            count: 0,
        };
        let data_value = standout_types::RenderData::from_serialize(&data).unwrap();
        let output = engine.render_named("greeting", &data_value).unwrap();
        assert_eq!(output, "Hello, World!");
    }

    #[test]
    fn test_minijinja_engine_template_error() {
        let engine = MiniJinjaEngine::new();
        let result = engine.render_template("{{ unclosed", &standout_types::RenderData::Null);
        assert!(result.is_err());
    }

    #[test]
    fn test_minijinja_engine_with_context() {
        let engine = MiniJinjaEngine::new();

        #[derive(Serialize)]
        struct Data {
            name: String,
        }

        let mut context = HashMap::new();
        context.insert(
            "version".to_string(),
            standout_types::RenderData::String("1.0.0".into()),
        );

        let data = Data {
            name: "Test".into(),
        };
        let data_value = standout_types::RenderData::from_serialize(&data).unwrap();
        let output = engine
            .render_with_context("{{ name }} v{{ version }}", &data_value, context)
            .unwrap();
        assert_eq!(output, "Test v1.0.0");
    }

    #[test]
    fn test_minijinja_engine_supports_features() {
        let engine = MiniJinjaEngine::new();
        assert!(engine.supports_includes());
        assert!(engine.supports_filters());
        assert!(engine.supports_control_flow());
    }

    #[test]
    fn width_policy_is_restored_after_a_filter_panics() {
        let mut engine = MiniJinjaEngine::new();
        engine.add_filter("panic_now", |_value: Value| -> String {
            panic!("intentional filter panic")
        });

        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = engine.render_template_with_render_widths(
                "{{ '≈' | panic_now }}",
                &standout_types::RenderData::Null,
                None,
                &AmbiguousWidth::Wide.into(),
            );
        }));
        assert!(panic.is_err());

        assert_eq!(
            engine
                .render_template(
                    "{{ '≈' | display_width }}",
                    &standout_types::RenderData::Null
                )
                .unwrap(),
            "1"
        );
    }

    #[test]
    fn every_render_entry_measures_with_the_policy_it_is_given() {
        let mut engine = MiniJinjaEngine::new();
        let template = "{{ value | display_width }}";
        engine.add_template("width", template).unwrap();
        let data = crate::test_data!({ "value": "≈⏲" });
        let context = || HashMap::from([("value".to_string(), crate::test_data!("≈⏲"))]);
        let null = standout_types::RenderData::Null;
        let policy = WidthCalculator::new(AmbiguousWidth::Wide)
            .with_glyph_widths(crate::GlyphWidths::new([("⏲", 2)]).unwrap());

        for (policy, expected) in [(&policy, "4"), (&WidthCalculator::default(), "2")] {
            let rendered = [
                engine.render_template_with_render_widths(template, &data, None, policy),
                engine.render_named_with_render_widths("width", &data, None, policy),
                engine.render_with_context_and_render_widths(
                    template,
                    &null,
                    context(),
                    None,
                    policy,
                ),
            ];
            for output in rendered {
                assert_eq!(output.unwrap(), expected);
            }
        }
        for output in [
            engine.render_template(template, &data),
            engine.render_named("width", &data),
            engine.render_with_context(template, &null, context()),
        ] {
            assert_eq!(output.unwrap(), "2");
        }
    }

    #[test]
    fn an_auto_render_measures_with_its_contexts_policy_for_a_name_and_for_a_source() {
        let mut engine = MiniJinjaEngine::new();
        let source = "{{ '≈⏲' | display_width }}";
        engine.add_template("width", source).unwrap();
        let theme = crate::Theme::new();
        let data = standout_types::RenderData::Null;
        let policy = WidthCalculator::new(AmbiguousWidth::Wide)
            .with_glyph_widths(crate::GlyphWidths::new([("⏲", 2)]).unwrap());
        let context = crate::context::RenderContext::with_policy(
            crate::Representation::Human,
            crate::StyleMode::Plain,
            None,
            &policy,
            &theme,
            &data,
        );
        for template in ["width", source] {
            let rendered = crate::render_auto_with_engine(
                &engine,
                template,
                &data,
                &theme,
                crate::StyleMode::Plain,
                &crate::context::ContextRegistry::new(),
                &context,
            );
            assert_eq!(rendered.unwrap(), "4", "{template}");
        }
    }

    #[test]
    fn the_plain_entries_are_the_width_entries_with_no_width_and_the_default_policy() {
        #[derive(Default)]
        struct Recording(std::cell::RefCell<Vec<(Option<usize>, WidthCalculator)>>);
        impl Recording {
            fn record(
                &self,
                terminal_width: Option<usize>,
                policy: &WidthCalculator,
            ) -> Result<String, RenderError> {
                self.0.borrow_mut().push((terminal_width, policy.clone()));
                Ok(String::new())
            }
        }
        impl TemplateEngine for Recording {
            fn render_template_with_render_widths(
                &self,
                _template: &str,
                _data: &standout_types::RenderData,
                terminal_width: Option<usize>,
                policy: &WidthCalculator,
            ) -> Result<String, RenderError> {
                self.record(terminal_width, policy)
            }
            fn add_template(&mut self, _name: &str, _source: &str) -> Result<(), RenderError> {
                Ok(())
            }
            fn render_named_with_render_widths(
                &self,
                _name: &str,
                _data: &standout_types::RenderData,
                terminal_width: Option<usize>,
                policy: &WidthCalculator,
            ) -> Result<String, RenderError> {
                self.record(terminal_width, policy)
            }
            fn has_template(&self, _name: &str) -> bool {
                true
            }
            fn render_with_context_and_render_widths(
                &self,
                _template: &str,
                _data: &standout_types::RenderData,
                _context: HashMap<String, standout_types::RenderData>,
                terminal_width: Option<usize>,
                policy: &WidthCalculator,
            ) -> Result<String, RenderError> {
                self.record(terminal_width, policy)
            }
            fn supports_includes(&self) -> bool {
                false
            }
            fn supports_filters(&self) -> bool {
                false
            }
            fn supports_control_flow(&self) -> bool {
                false
            }
        }

        let engine = Recording::default();
        let null = standout_types::RenderData::Null;
        engine.render_template("", &null).unwrap();
        engine.render_named("", &null).unwrap();
        engine
            .render_with_context("", &null, HashMap::new())
            .unwrap();
        assert_eq!(
            *engine.0.borrow(),
            vec![(None, WidthCalculator::default()); 3]
        );
    }

    #[test]
    fn table_helpers_use_render_width_unless_explicitly_overridden() {
        let engine = MiniJinjaEngine::new();
        let data = standout_types::RenderData::Null;
        let tabular = r#"{% set t = tabular([{"width": "fill"}]) %}{{ t.row(["x"]) }}"#;
        let table = r#"{% set t = table([{"width": "fill"}]) %}{{ t.row(["x"]) }}"#;
        let explicit_tabular =
            r#"{% set t = tabular([{"width": "fill"}], width=23) %}{{ t.row(["x"]) }}"#;
        let explicit_table =
            r#"{% set t = table([{"width": "fill"}], width=23) %}{{ t.row(["x"]) }}"#;

        for template in [tabular, table] {
            let output = engine
                .render_template_with_render_widths(
                    template,
                    &data,
                    Some(37),
                    &WidthCalculator::default(),
                )
                .unwrap();
            assert_eq!(output.chars().count(), 37);
        }

        for template in [explicit_tabular, explicit_table] {
            let output = engine
                .render_template_with_render_widths(
                    template,
                    &data,
                    Some(37),
                    &WidthCalculator::default(),
                )
                .unwrap();
            assert_eq!(output.chars().count(), 23);
        }
    }

    #[test]
    fn table_helpers_fall_back_to_eighty_columns_without_a_render_width() {
        let engine = MiniJinjaEngine::new();
        let data = standout_types::RenderData::Null;

        for template in [
            r#"{% set t = tabular([{"width": "fill"}]) %}{{ t.row(["x"]) }}"#,
            r#"{% set t = table([{"width": "fill"}]) %}{{ t.row(["x"]) }}"#,
        ] {
            let output = engine
                .render_template_with_render_widths(
                    template,
                    &data,
                    None,
                    &WidthCalculator::default(),
                )
                .unwrap();
            assert_eq!(output.chars().count(), 80);
        }
    }
}
