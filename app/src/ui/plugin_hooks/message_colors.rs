//! MessageColors (`src/equicordplugins/messageColors`, GPL-3.0-or-later):
//! applies color swatches, backgrounds, or foreground colors to color codes inside message text,
//! and cooperates with ToneIndicators while preserving inline span index alignment.

use super::super::tooltip::{Body, Side, Tip};
use crate::inline::{BoxStyle, Piece};
use crate::plugins::State;
use crate::plugins::message_colors::{BlockDisplayType, ColorSegment, RenderType, split_colors};
use crate::plugins::tone_indicators::{ToneSegment, split_tone_segments};
use dc_markdown::{Kind, Span};
use gpui::{Hsla, Rgba, px};
use serde_json::Value;
use std::borrow::Cow;

const ID: &str = "MessageColors";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct Settings {
    pub render_type: RenderType,
    pub short_hex: bool,
    pub block_view: BlockDisplayType,
}

#[derive(Clone, Default)]
pub(in crate::ui) struct SpanDecor {
    pub color: Option<Hsla>,
    pub boxed: Option<BoxStyle>,
    pub underline: bool,
    pub tip: Option<Tip>,
}

pub(super) fn read_in(state: &State) -> Option<Settings> {
    if !state.is_on(ID) {
        return None;
    }
    let render_type = state
        .value(ID, "renderType")
        .as_i64()
        .map_or(RenderType::Foreground, RenderType::from_int);
    let short_hex = state.value(ID, "enableShortHexCodes") == Value::Bool(true);
    let block_view = state
        .value(ID, "blockView")
        .as_i64()
        .map_or(BlockDisplayType::Right, BlockDisplayType::from_int);
    Some(Settings {
        render_type,
        short_hex,
        block_view,
    })
}

pub(in crate::ui) fn current() -> Option<Settings> {
    if crate::plugins::bypassed() {
        return None;
    }
    crate::plugins::with(read_in)
}

fn swatch_box(color: Hsla) -> BoxStyle {
    BoxStyle {
        padding_x: px(1.),
        height: px(12.),
        top: px(3.),
        background: color,
        border: color,
        radius: px(2.),
        text_line_height: px(12.),
        text_top: px(0.),
        ..BoxStyle::default()
    }
}

/// Expands markdown `spans` for `MessageColors` and `ToneIndicators`, returning a 1-to-1 decorator table
/// so all piece indices in `wire_inline_spans` remain aligned.
pub(in crate::ui) fn decorate_spans<'a>(
    spans: &'a [Span],
) -> (Cow<'a, [Span]>, Vec<Option<SpanDecor>>) {
    let mc = current();
    let ti = super::tone_indicators::current();
    if mc.is_none() && ti.is_none() {
        return (Cow::Borrowed(spans), Vec::new());
    }

    let mut out_spans = Vec::with_capacity(spans.len());
    let mut out_decor = Vec::with_capacity(spans.len());

    for span in spans {
        if !matches!(span.kind, Kind::Text) || span.style.code || span.text.is_empty() {
            out_spans.push(span.clone());
            out_decor.push(None);
            continue;
        }

        let stage1: Vec<(String, Option<String>)> = if let Some(ti_cfg) = &ti {
            split_tone_segments(&span.text, &ti_cfg.prefix, &ti_cfg.custom)
                .into_iter()
                .map(|seg| match seg {
                    ToneSegment::Plain(s) => (s.to_owned(), None),
                    ToneSegment::Indicator { raw, meaning } => {
                        (raw.to_owned(), Some(format!("{raw}: {meaning}")))
                    }
                })
                .collect()
        } else {
            vec![(span.text.clone(), None)]
        };

        for (seg_text, ti_tip) in stage1 {
            if seg_text.is_empty() {
                continue;
            }
            if let Some(meaning) = ti_tip {
                let mut sub = span.clone();
                sub.text = seg_text;
                out_spans.push(sub);
                out_decor.push(Some(SpanDecor {
                    underline: true,
                    tip: Some(Tip::body(Body::Text(meaning.into()), Side::Top)),
                    ..SpanDecor::default()
                }));
                continue;
            }
            if let Some(cfg) = mc {
                for cseg in split_colors(&seg_text, cfg.short_hex) {
                    match cseg {
                        ColorSegment::Plain(txt) => {
                            if !txt.is_empty() {
                                let mut sub = span.clone();
                                sub.text = txt.to_owned();
                                out_spans.push(sub);
                                out_decor.push(None);
                            }
                        }
                        ColorSegment::Color {
                            text,
                            hsla,
                            is_dark,
                        } => match cfg.render_type {
                            RenderType::Foreground => {
                                let mut sub = span.clone();
                                sub.text = text.to_owned();
                                out_spans.push(sub);
                                out_decor.push(Some(SpanDecor {
                                    color: Some(hsla),
                                    ..SpanDecor::default()
                                }));
                            }
                            RenderType::Background => {
                                let fg: Hsla = if is_dark {
                                    Rgba {
                                        r: 1.0,
                                        g: 1.0,
                                        b: 1.0,
                                        a: 1.0,
                                    }
                                    .into()
                                } else {
                                    Rgba {
                                        r: 0.08,
                                        g: 0.08,
                                        b: 0.09,
                                        a: 1.0,
                                    }
                                    .into()
                                };
                                let mut sub = span.clone();
                                sub.text = text.to_owned();
                                out_spans.push(sub);
                                out_decor.push(Some(SpanDecor {
                                    color: Some(fg),
                                    boxed: Some(BoxStyle {
                                        padding_x: px(3.),
                                        height: px(18.),
                                        top: px(1.),
                                        background: hsla,
                                        border: hsla,
                                        radius: px(4.),
                                        text_line_height: px(16.),
                                        text_top: px(0.),
                                        ..BoxStyle::default()
                                    }),
                                    ..SpanDecor::default()
                                }));
                            }
                            RenderType::Block => {
                                let left = matches!(
                                    cfg.block_view,
                                    BlockDisplayType::Left | BlockDisplayType::Both
                                );
                                let right = matches!(
                                    cfg.block_view,
                                    BlockDisplayType::Right | BlockDisplayType::Both
                                );
                                if left {
                                    let mut sw = span.clone();
                                    sw.text = "   ".to_owned();
                                    out_spans.push(sw);
                                    out_decor.push(Some(SpanDecor {
                                        boxed: Some(swatch_box(hsla)),
                                        ..SpanDecor::default()
                                    }));
                                    let mut gap = span.clone();
                                    gap.text = " ".to_owned();
                                    out_spans.push(gap);
                                    out_decor.push(None);
                                }
                                let mut sub = span.clone();
                                sub.text = text.to_owned();
                                out_spans.push(sub);
                                out_decor.push(None);
                                if right {
                                    let mut gap = span.clone();
                                    gap.text = " ".to_owned();
                                    out_spans.push(gap);
                                    out_decor.push(None);
                                    let mut sw = span.clone();
                                    sw.text = "   ".to_owned();
                                    out_spans.push(sw);
                                    out_decor.push(Some(SpanDecor {
                                        boxed: Some(swatch_box(hsla)),
                                        ..SpanDecor::default()
                                    }));
                                }
                            }
                        },
                    }
                }
            } else {
                let mut sub = span.clone();
                sub.text = seg_text;
                out_spans.push(sub);
                out_decor.push(None);
            }
        }
    }

    (Cow::Owned(out_spans), out_decor)
}

pub(in crate::ui) fn apply_piece_decor(piece: &mut Piece, decor: Option<&SpanDecor>) {
    let Some(decor) = decor else {
        return;
    };
    if let Some(c) = decor.color {
        piece.color = c;
    }
    if let Some(b) = &decor.boxed {
        let mut boxed = b.clone();
        if boxed.height == px(18.) {
            boxed.height = piece.size + px(4.);
            boxed.text_line_height = piece.size + px(2.);
        }
        piece.boxed = Some(boxed);
    }
    if decor.underline {
        piece.underline = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn off_state_and_settings_follow_message_colors() {
        assert_eq!(read_in(&State::default()), None);
        let mut state = State::default();
        state.set_enabled(ID, true);
        let defaults = read_in(&state).expect("defaults");
        assert_eq!(defaults.render_type, RenderType::Foreground);
        assert!(defaults.short_hex);
        assert_eq!(defaults.block_view, BlockDisplayType::Right);

        state.set_value(ID, "renderType", &json!(0));
        state.set_value(ID, "enableShortHexCodes", &json!(false));
        state.set_value(ID, "blockView", &json!(2));
        let custom = read_in(&state).expect("custom");
        assert_eq!(custom.render_type, RenderType::Block);
        assert!(!custom.short_hex);
        assert_eq!(custom.block_view, BlockDisplayType::Both);
    }
}
