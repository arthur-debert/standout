- Terminal layout measures complete Unicode sequences across styles and cuts text at
  grapheme boundaries. Tables, padding, wrapping, and truncation share one width
  policy per render, a `WidthCalculator`: the ambiguous-width choice plus `GlyphWidths`,
  a table of exact widths for single graphemes that apps and renderers can declare.
  OSC, DCS, SOS, PM and APC control strings occupy no columns, and a cut inside an
  OSC 8 hyperlink closes the link. A truncated or wrapped fragment of tagged text
  keeps its literal brackets escaped, so it stays balanced and within its width.
  Every line of a bordered table has the same width under any policy.

  Breaking:
  - `TargetProperties` replaces `ambiguous_width` with
    `width_policy: Option<WidthCalculator>` and is no longer `Copy`; `None` lets the
    `App` or `Renderer` doing the render supply its own policy. Code listing every
    field should add `width_policy: None`.
  - `WidthCalculator` is no longer `Copy`, its `policy()` accessor is
    `ambiguous_width()`, and functions taking a policy accept `&WidthCalculator` or
    an `AmbiguousWidth`.
  - The tabular `*_with_ambiguous_width` constructors and helpers are `*_with_policy`.
    `RenderContext::with_ambiguous_width` is `with_policy`, and
    `RenderContext::ambiguous_width()` is the `width_policy` field.
  - `TemplateEngine` implementors provide the three `*_with_render_widths` methods,
    which take the terminal width and `&WidthCalculator`; `render_template`,
    `render_named` and `render_with_context` are provided, and the `*_with_width`
    methods are gone.
  - `TestHarness` runs measure with the app's width policy unless `ambiguous_width`
    or `glyph_widths` replaces that setting; they previously defaulted to narrow.
  - `char_width` measures a control character as `text_width` does, one column.
