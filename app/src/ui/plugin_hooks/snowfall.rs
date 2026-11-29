//! Snowfall (`src/equicordplugins/snowfall/index.tsx`, GPL-3.0-or-later):
//! renders animated snowflakes over the client viewport without blocking pointer input.

use super::super::Root;
use crate::plugins::snowfall::{SnowField, SnowType};
use crate::plugins::{self, State};
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div, px, rgba};
use std::cell::RefCell;
use std::time::{Duration, Instant};

const ID: &str = "Snowfall";

#[derive(Clone, Copy, Debug)]
struct Cfg {
    snow_type: SnowType,
    max_size: f32,
    speed: f32,
    flakes_per_second: f32,
}

struct HookState {
    field: SnowField,
    last_tick: Instant,
    ticking: bool,
}

impl Default for HookState {
    fn default() -> Self {
        Self {
            field: SnowField::default(),
            last_tick: Instant::now(),
            ticking: false,
        }
    }
}

thread_local! {
    static STATE: RefCell<HookState> = RefCell::new(HookState::default());
}

fn read_in(state: &State) -> Option<Cfg> {
    if !state.is_on(ID) {
        return None;
    }
    let kind_str = state
        .value(ID, "typeOfSnow")
        .as_str()
        .unwrap_or("text")
        .to_owned();
    let max_size = state.value(ID, "maxSize").as_f64().unwrap_or(30.0) as f32;
    let speed = state.value(ID, "speed").as_f64().unwrap_or(50.0) as f32;
    let flakes_per_second = state.value(ID, "flakesPerSecond").as_f64().unwrap_or(5.0) as f32;
    Some(Cfg {
        snow_type: SnowType::parse(&kind_str),
        max_size,
        speed,
        flakes_per_second,
    })
}

pub(in crate::ui) fn on() -> bool {
    !plugins::bypassed() && plugins::with(read_in).is_some()
}

impl Root {
    pub(in crate::ui) fn snowfall_tick_start(&self, cx: &mut Context<Self>) {
        if !on() {
            STATE.with(|c| {
                c.borrow_mut().field.clear();
            });
            return;
        }
        let start = STATE.with(|c| {
            let mut st = c.borrow_mut();
            if st.ticking {
                false
            } else {
                st.ticking = true;
                st.last_tick = Instant::now();
                true
            }
        });
        if !start {
            return;
        }
        let root = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let keep = root
                    .update(cx, |this, cx| {
                        let Some(cfg) = (!plugins::bypassed())
                            .then(|| plugins::with(read_in))
                            .flatten()
                        else {
                            STATE.with(|c| {
                                let mut st = c.borrow_mut();
                                st.field.clear();
                                st.ticking = false;
                            });
                            return false;
                        };
                        if !this.notification_focused {
                            STATE.with(|c| c.borrow_mut().last_tick = Instant::now());
                            return true;
                        }
                        let vp = this.viewport;
                        STATE.with(|c| {
                            let mut st = c.borrow_mut();
                            let now = Instant::now();
                            let dt = now.duration_since(st.last_tick).as_secs_f32();
                            st.last_tick = now;
                            st.field
                                .tick(dt, vp, cfg.max_size, cfg.speed, cfg.flakes_per_second);
                        });
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    pub(in crate::ui) fn snowfall_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cfg = (!plugins::bypassed())
            .then(|| plugins::with(read_in))
            .flatten()?;
        self.snowfall_tick_start(cx);
        let flakes = STATE.with(|c| c.borrow().field.flakes.clone());
        if flakes.is_empty() {
            return None;
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .overflow_hidden()
                .children(flakes.into_iter().map(|flake| {
                    let alpha = (flake.opacity * 255.0).clamp(16.0, 255.0) as u32;
                    let fill = rgba(0xffffff00 | alpha);
                    let node = div().absolute().left(px(flake.x)).top(px(flake.y));
                    match cfg.snow_type {
                        SnowType::Solid => node
                            .size(px((flake.size * 0.45).max(4.0)))
                            .rounded_full()
                            .bg(fill)
                            .into_any_element(),
                        SnowType::Image => node
                            .text_size(px(flake.size))
                            .line_height(px(flake.size))
                            .text_color(fill)
                            .child("✻")
                            .into_any_element(),
                        SnowType::Text => node
                            .text_size(px(flake.size))
                            .line_height(px(flake.size))
                            .text_color(fill)
                            .child(flake.glyph)
                            .into_any_element(),
                    }
                }))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_by_default_and_reads_all_settings() {
        let mut state = State::default();
        assert!(read_in(&state).is_none());
        state.set_enabled(ID, true);
        let cfg = read_in(&state).expect("enabled");
        assert_eq!(cfg.snow_type, SnowType::Text);
        assert_eq!(cfg.max_size, 30.0);
        assert_eq!(cfg.speed, 50.0);
        assert_eq!(cfg.flakes_per_second, 5.0);
    }
}
