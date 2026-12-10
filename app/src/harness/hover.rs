//! Hover to paint, on the hidden desktop. Capture only.
//!
//! `hover sweep <x> <y> <dy> <count> <gap ms> <label>`: the pointer moves `count` times through the window's own
//! procedure (`native move`), to `y`, `y + dy`, `y + 2dy` and so on down the column at `x`, one move every `gap` ms
//! (a slow gap lets every hover settle). For every move:
//! - hover to paint: from sending the move to the end of the first frame the window then draws (the vsync wait plus
//!   the draw);
//! - hover to tip frame: from sending the move to the build of the first frame that has the new tooltip in it at all
//!   (`tooltip::present_since`), the frame that answers the hover;
//! - hover to tooltip: the same, to the first frame that shows it at half opacity or more (`tooltip::shown_since`),
//!   which adds the tooltip's spring.
//!
//! Moves whose frame or tooltip did not come before the next move count as `missed`, `untipped` and `unshown`.
//!
//! `hover stream <x> <y0> <y1> <step> <every ms> <label>`: a hand sweeping the column: the pointer moves `step`
//! pixels every `every` ms from `y0` to `y1`. For every tooltip a hover asked for (`tooltip::wanted_since`): the time
//! from the hover to the first frame with it in, and how many were never drawn before the next one replaced them; and
//! the time between the frames drawn during the stream.
//!
//! Both send the moves straight to the window procedure, keep the pointer in the window while they run
//! (`native::hold_hover`), and report what a drawn frame cost, and how many region views, notifies of the main view
//! and main-view renders each frame took.

use gpui::{AnyWindowHandle, AsyncApp, SharedString, point, px};
use std::time::{Duration, Instant};

/// The `p`th percentile of sorted `values`.
fn percentile(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.;
    }
    let at = ((values.len() - 1) as f64 * p).round() as usize;
    values[at.min(values.len() - 1)]
}

fn region_renders() -> u64 {
    crate::ui::regions::counters()
        .iter()
        .map(|(count, _)| count)
        .sum()
}

fn ms(from: Instant, to: Instant) -> f64 {
    to.saturating_duration_since(from).as_secs_f64() * 1000.
}

pub(super) struct Sweep {
    pub x: f32,
    pub y: f32,
    pub dy: f32,
    pub count: usize,
    pub gap: Duration,
}

pub(super) async fn run(
    sweep: Sweep,
    label: &str,
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> String {
    let mut paints = Vec::with_capacity(sweep.count);
    let mut tips = Vec::with_capacity(sweep.count);
    let mut presents = Vec::with_capacity(sweep.count);
    let frames0 = gpui::frame_totals();
    let (renders0, build0, _, _) = crate::perf::build_totals();
    let regions0 = region_renders();
    let wakes0 = crate::ui::regions::root_wakes();
    let Some(target) = super::native::target(window, cx) else {
        return format!("hover sweep {label}: window unavailable");
    };
    super::native::hold_hover(true);
    for step in 0..sweep.count {
        let position = point(px(sweep.x), px(sweep.y + sweep.dy * step as f32));
        let before: Option<SharedString> = crate::ui::tooltip::shown_since().map(|(key, _)| key);
        let before_present: Option<SharedString> =
            crate::ui::tooltip::present_since().map(|(key, _)| key);
        let sent = Instant::now();
        let next = sent + sweep.gap;
        super::native::send_move(target, position, cx).await;
        let handled = Instant::now();
        let (mut paint, mut tip, mut present) = (None, None, None);
        while Instant::now() < next && (paint.is_none() || tip.is_none() || present.is_none()) {
            if paint.is_none() {
                paint = cx
                    .update(|cx| cx.last_draw_at())
                    .filter(|last| *last > handled);
            }
            if present.is_none() {
                present = crate::ui::tooltip::present_since()
                    .filter(|(key, at)| Some(key) != before_present.as_ref() && *at > sent)
                    .map(|(_, at)| at);
            }
            if tip.is_none() {
                tip = crate::ui::tooltip::shown_since()
                    .filter(|(key, at)| Some(key) != before.as_ref() && *at > sent)
                    .map(|(_, at)| at);
            }
            cx.background_executor()
                .timer(Duration::from_millis(1))
                .await;
        }
        paints.extend(paint.map(|at| ms(sent, at)));
        tips.extend(tip.map(|at| ms(sent, at)));
        presents.extend(present.map(|at| ms(sent, at)));
        let left = next.saturating_duration_since(Instant::now());
        cx.background_executor().timer(left).await;
    }
    super::native::hold_hover(false);
    let frames1 = gpui::frame_totals();
    let (renders1, build1, _, _) = crate::perf::build_totals();
    format!(
        "hover sweep {label}: moves={} gap_ms={} missed={} hover_to_paint_ms_{} untipped={} \
         hover_to_tip_frame_ms_{} unshown={} hover_to_tooltip_ms_{} frames={} {}",
        sweep.count,
        sweep.gap.as_millis(),
        sweep.count - paints.len(),
        spread(&mut paints),
        sweep.count - presents.len(),
        spread(&mut presents),
        sweep.count - tips.len(),
        spread(&mut tips),
        frames1.2 - frames0.2,
        cost(
            frames0,
            frames1,
            (renders0, build0),
            (renders1, build1),
            (regions0, wakes0),
        ),
    )
}

/// `p50=.. p90=.. max=..` of `values`, sorted in place.
fn spread(values: &mut [f64]) -> String {
    values.sort_by(f64::total_cmp);
    format!(
        "p50={:.2} p90={:.2} max={:.2}",
        percentile(values, 0.5),
        percentile(values, 0.9),
        values.last().copied().unwrap_or(0.)
    )
}

/// What the frames drawn between two readings of the counters cost.
fn cost(
    frames0: (u64, u64, u64),
    frames1: (u64, u64, u64),
    (renders0, build0): (u64, f64),
    (renders1, build1): (u64, f64),
    (regions0, wakes0): (u64, u64),
) -> String {
    let presented = (frames1.2 - frames0.2).max(1) as f64;
    format!(
        "draw_ms_per_frame={:.3} present_ms_per_frame={:.3} region_renders_per_frame={:.2} \
         main_notifies_per_frame={:.2} main_renders_per_frame={:.2} main_build_ms_per_render={:.3}",
        (frames1.0 - frames0.0) as f64 / 1e6 / presented,
        (frames1.1 - frames0.1) as f64 / 1e6 / presented,
        (region_renders() - regions0) as f64 / presented,
        (crate::ui::regions::root_wakes() - wakes0) as f64 / presented,
        (renders1 - renders0) as f64 / presented,
        (build1 - build0) / (renders1 - renders0).max(1) as f64,
    )
}

pub(super) struct Stream {
    pub x: f32,
    pub from: f32,
    pub to: f32,
    pub step: f32,
    pub every: Duration,
}

pub(super) async fn stream(
    stream: Stream,
    label: &str,
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> String {
    let last_draw = |cx: &mut AsyncApp| cx.update(|cx| cx.last_draw_at());
    let Some(target) = super::native::target(window, cx) else {
        return format!("hover stream {label}: window unavailable");
    };
    super::native::hold_hover(true);
    let step = if stream.to >= stream.from {
        stream.step.abs()
    } else {
        -stream.step.abs()
    };
    let moves = (((stream.to - stream.from) / step).floor() as usize) + 1;
    let mut wanted: Vec<(SharedString, Instant)> = Vec::new();
    let mut presents: Vec<(SharedString, Instant)> = Vec::new();
    let mut draws: Vec<Instant> = Vec::new();
    let mut seen_wanted = crate::ui::tooltip::wanted_since();
    let mut seen_present = crate::ui::tooltip::present_since();
    let mut seen_draw = last_draw(cx);
    let frames0 = gpui::frame_totals();
    let (renders0, build0, _, _) = crate::perf::build_totals();
    let regions0 = region_renders();
    let wakes0 = crate::ui::regions::root_wakes();
    let started = Instant::now();
    let mut poll = |cx: &mut AsyncApp,
                    wanted: &mut Vec<(SharedString, Instant)>,
                    presents: &mut Vec<(SharedString, Instant)>,
                    draws: &mut Vec<Instant>| {
        let now_wanted = crate::ui::tooltip::wanted_since();
        if now_wanted != seen_wanted {
            wanted.extend(now_wanted.clone());
            seen_wanted = now_wanted;
        }
        let now_present = crate::ui::tooltip::present_since();
        if now_present != seen_present {
            presents.extend(now_present.clone());
            seen_present = now_present;
        }
        let now_draw = last_draw(cx);
        if now_draw != seen_draw {
            draws.extend(now_draw);
            seen_draw = now_draw;
        }
    };
    for index in 0..moves {
        let due = started + stream.every * index as u32;
        let position = point(px(stream.x), px(stream.from + step * index as f32));
        super::native::send_move(target, position, cx).await;
        poll(cx, &mut wanted, &mut presents, &mut draws);
        while Instant::now() < due + stream.every {
            cx.background_executor()
                .timer(Duration::from_millis(1))
                .await;
            poll(cx, &mut wanted, &mut presents, &mut draws);
        }
    }
    let ended = Instant::now();
    let frames1 = gpui::frame_totals();
    let (renders1, build1, _, _) = crate::perf::build_totals();
    let cost = cost(
        frames0,
        frames1,
        (renders0, build0),
        (renders1, build1),
        (regions0, wakes0),
    );
    // The last tooltip asked for gets its time to come in.
    while Instant::now() < ended + Duration::from_millis(150) {
        cx.background_executor()
            .timer(Duration::from_millis(1))
            .await;
        poll(cx, &mut wanted, &mut presents, &mut draws);
    }
    super::native::hold_hover(false);
    let mut latencies = Vec::new();
    let mut undrawn = 0;
    for (index, (key, at)) in wanted.iter().enumerate() {
        let replaced = wanted.get(index + 1).map(|(_, next)| *next);
        let drawn = presents.iter().find(|(drawn, when)| {
            drawn == key && when >= at && replaced.is_none_or(|next| *when <= next)
        });
        match drawn {
            Some((_, when)) => latencies.push(ms(*at, *when)),
            None => undrawn += 1,
        }
    }
    let mut gaps: Vec<f64> = draws
        .windows(2)
        .filter(|pair| pair[1] <= ended)
        .map(|pair| ms(pair[0], pair[1]))
        .collect();
    format!(
        "hover stream {label}: moves={moves} every_ms={} wanted={} undrawn={undrawn} hover_to_tip_frame_ms_{} \
         frame_gap_ms_{} frames={} {cost}",
        stream.every.as_millis(),
        wanted.len(),
        spread(&mut latencies),
        spread(&mut gaps),
        frames1.2 - frames0.2,
    )
}

#[cfg(test)]
mod tests {
    use super::percentile;

    #[test]
    fn percentiles_of_sorted_latencies() {
        let values = [1., 2., 3., 4., 5.];
        assert_eq!(percentile(&values, 0.5), 3.);
        assert_eq!(percentile(&values, 0.9), 5.);
        assert_eq!(percentile(&[], 0.5), 0.);
    }
}
