- Terminal layout measures complete Unicode sequences across styles and cuts text at
  grapheme boundaries. Tables, padding, wrapping, and truncation share the render's
  width settings. Apps and renderers can declare exact glyph widths with `GlyphWidths`.
  Code constructing `TargetProperties` by listing every field should add
  `glyph_widths: Default::default()` to keep Unicode defaults.
