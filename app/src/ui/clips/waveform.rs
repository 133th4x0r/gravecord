//! The waveform row of the editor's timeline: module 423699 `eO` draws, from the clip's voice tracks, what the worker
//! of chunk 33197 computes, in a 32px row (`waveform_wUYaqe`) between the ruler and the strip.
use gpui::{AnyElement, Bounds, canvas, div, fill, point, prelude::*, px, size};
use std::sync::Arc;

/// `.waveform_wUYaqe{height:32px}`.
pub(super) const HEIGHT: f32 = 32.;
/// `waveformBlockWidth` of module 335416: the CSS pixels each bar's slot takes.
const BLOCK: f32 = 2.;
/// `waveformBarWidth` of module 335416: the bar's share of its slot, at the slot's right.
const BAR: f32 = 0.5;

/// Whether a track is one the waveform shows (`trackName.includes(":voice")`; our files name it `voice`).
pub(super) fn is_voice(name: &str) -> bool {
    name.contains("voice")
}

/// Visit the selected tracks without allocating a full timeline. Stop
/// between blocks if the user closes the editor during a resize.
fn visit_mix(
    mix: &mut dc_clips::preview_audio::PreviewMix,
    length: usize,
    cancelled: &std::sync::atomic::AtomicBool,
    mut visit: impl FnMut(&[f32]),
) -> bool {
    let mut block = [0f32; 4096];
    for start in (0..length).step_by(block.len()) {
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            return false;
        }
        let len = (length - start).min(block.len());
        let mixed = &mut block[..len];
        mix.read(start, mixed);
        visit(mixed);
    }
    true
}

/// The worker in chunk 33197 sums the voice tracks and scales peaks over
/// one before dividing samples into equal parts. Keep that order, including
/// the incomplete last bar when calculating the peak.
pub(super) fn preview_bars(
    tracks: Vec<Arc<dc_clips::preview_audio::PreviewTrack>>,
    width: f32,
    cancelled: &std::sync::atomic::AtomicBool,
) -> Vec<f32> {
    let count = (width / BLOCK).floor().max(0.) as usize;
    let bounded = matches!(tracks.as_slice(),[track] if track.is_indexed());
    let mut mix = dc_clips::preview_audio::PreviewMix::new(tracks);
    let length = mix.len();
    let per = length.checked_div(count).unwrap_or(0);
    if per == 0 {
        return Vec::new();
    }
    // An indexed Opus track already clamps each sample. A single voice
    // track therefore only needs one pass when the user resizes.
    let mut peak = 1.0f32;
    if !bounded
        && !visit_mix(&mut mix, length, cancelled, |block| {
            peak = block.iter().fold(peak, |m, sample| m.max(sample.abs()));
        })
    {
        return Vec::new();
    }
    let mut means = Vec::with_capacity(count);
    let mut total = 0.0f32;
    let mut left = per;
    if !visit_mix(&mut mix, count * per, cancelled, |mut block| {
        while !block.is_empty() {
            let (part, rest) = block.split_at(left.min(block.len()));
            total = part
                .iter()
                .fold(total, |sum, sample| sum + (sample / peak).abs());
            left -= part.len();
            if left == 0 {
                means.push(total / per as f32);
                left = per;
                total = 0.;
            }
            block = rest;
        }
    }) {
        return Vec::new();
    }
    let largest = means.iter().copied().fold(0.001, f32::max);
    means.into_iter().map(|mean| mean / largest).collect()
}

/// Visit a mix in order without allocating a second full-length PCM
/// buffer. Single-track voice recordings can be read directly.
#[cfg(test)]
fn visit_pcm(tracks: &[&[f32]], length: usize, mut visit: impl FnMut(&[f32])) {
    if let [only] = tracks {
        visit(&only[..length]);
        return;
    }
    let mut block = [0f32; 4096];
    for start in (0..length).step_by(block.len()) {
        let len = (length - start).min(block.len());
        let mixed = &mut block[..len];
        mixed.fill(0.);
        for track in tracks {
            if let Some(chunk) = track.get(start..) {
                for (total, sample) in mixed.iter_mut().zip(chunk) {
                    *total += sample;
                }
            }
        }
        visit(mixed);
    }
}

/// The bars for a row `width` CSS pixels wide, each 0 to 1 (the worker's `a`): the tracks are summed and scaled down
/// when they pass full scale, split into `floor(width / 2)` equal parts, and each part's mean magnitude is divided by
/// the largest of them (`.001` at least).
#[cfg(test)]
fn bars(tracks: &[&[f32]], width: f32) -> Vec<f32> {
    let count = (width / BLOCK).floor().max(0.) as usize;
    let length = tracks.iter().map(|track| track.len()).max().unwrap_or(0);
    let per = length.checked_div(count).unwrap_or(0);
    if per == 0 {
        return Vec::new();
    }
    // The peak includes an incomplete last bar, as in the full-buffer
    // calculation. Keep the original order of the floating-point sums.
    let mut peak = 1.0f32;
    visit_pcm(tracks, length, |block| {
        peak = block.iter().fold(peak, |m, sample| m.max(sample.abs()));
    });
    let mut means = Vec::with_capacity(count);
    let mut total = 0.0f32;
    let mut left = per;
    visit_pcm(tracks, count * per, |mut block| {
        while !block.is_empty() {
            let (part, rest) = block.split_at(left.min(block.len()));
            total = part
                .iter()
                .fold(total, |sum, sample| sum + (sample / peak).abs());
            left -= part.len();
            if left == 0 {
                means.push(total / per as f32);
                left = per;
                total = 0.;
            }
            block = rest;
        }
    });
    let largest = means.iter().copied().fold(0.001, f32::max);
    means.into_iter().map(|mean| mean / largest).collect()
}

/// The row at `width`: the bars from the bottom in `--background-mod-strong`, the corners cut at 8px.
pub(super) fn row(bars: Option<Arc<Vec<f32>>>, width: f32) -> AnyElement {
    let fillcolor = super::super::color("--background-mod-strong");
    div()
        .flex_none()
        .w(px(width))
        .h(px(HEIGHT))
        .rounded(px(8.))
        .overflow_hidden()
        .children(bars.map(|bars| {
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let slot = bounds.size.width / bars.len().max(1) as f32;
                    for (index, bar) in bars.iter().enumerate() {
                        let high = bounds.size.height * *bar;
                        window.paint_quad(fill(
                            Bounds::new(
                                point(
                                    bounds.origin.x + slot * (index as f32 + 1. - BAR),
                                    bounds.origin.y + bounds.size.height - high,
                                ),
                                size(slot * BAR, high),
                            ),
                            fillcolor,
                        ));
                    }
                },
            )
            .size_full()
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_and_resident_waveforms_match_after_resize_and_close_can_cancel() {
        use dc_clips::{
            preview_audio::PreviewTrack,
            audio::{decode_track_mono, encode_stereo_packets},
        };
        let input = (0..192_000)
            .map(|i| (i as f32 * 0.191).sin())
            .collect::<Vec<f32>>();
        let (skip, packets) = encode_stereo_packets(&input);
        let expected = decode_track_mono(2, skip, &packets);
        let track = PreviewTrack::build(2, skip, packets, || false).unwrap();
        assert!(track.is_indexed());
        let cancelled = std::sync::atomic::AtomicBool::new(false);
        for width in [671., 1080., 417.] {
            assert_eq!(
                preview_bars(vec![track.clone()], width, &cancelled),
                bars(&[&expected], width)
            );
            assert_eq!(
                preview_bars(vec![track.clone(), track.clone()], width, &cancelled),
                bars(&[&expected, &expected], width)
            );
        }
        cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(preview_bars(vec![track], 671., &cancelled).is_empty());
    }

    #[test]
    fn block_mixing_preserves_bar_heights_across_unequal_tracks_and_unshown_tails() {
        let a: Vec<f32> = (0..23047).map(|i| ((i as f32) * 0.27).sin()).collect();
        let b: Vec<f32> = (0..9713).map(|i| ((i as f32) * 0.19).cos()).collect();
        let mut c = vec![0.0001; a.len()];
        *c.last_mut().unwrap() = 3.0;
        for tracks in [
            vec![a.as_slice()],
            vec![b.as_slice(), a.as_slice()],
            vec![c.as_slice(), &[]],
            vec![b.as_slice(), c.as_slice(), a.as_slice()],
        ] {
            for width in [2., 8., 186., 611.5, 1274., 1280.] {
                let count = (width / BLOCK).floor() as usize;
                let length = tracks.iter().map(|t| t.len()).max().unwrap();
                let per = length / count;
                let mut full = vec![0f32; length];
                for track in &tracks {
                    for (sum, sample) in full.iter_mut().zip(*track) {
                        *sum += sample;
                    }
                }
                let peak = full.iter().fold(1.0f32, |m, s| m.max(s.abs()));
                for sample in &mut full {
                    *sample /= peak;
                }
                let mut expected: Vec<_> = full
                    .chunks_exact(per)
                    .take(count)
                    .map(|part| part.iter().map(|s| s.abs()).sum::<f32>() / per as f32)
                    .collect();
                let largest = expected.iter().copied().fold(0.001, f32::max);
                for bar in &mut expected {
                    *bar /= largest;
                }
                assert_eq!(bars(&tracks, width), expected);
            }
        }
    }

    #[test]
    fn a_row_gets_one_bar_per_two_pixels() {
        let samples = vec![0.5f32; 1000];
        assert_eq!(bars(&[&samples], 100.).len(), 50);
        assert_eq!(bars(&[&samples], 101.9).len(), 50);
        assert!(bars(&[&samples], 1.).is_empty());
        assert!(bars(&[], 100.).is_empty());
    }

    #[test]
    fn the_loudest_part_is_full_height() {
        let mut samples = vec![0.1f32; 400];
        for sample in &mut samples[100..200] {
            *sample = -0.4;
        }
        let found = bars(&[&samples], 8.);
        assert_eq!(found.len(), 4);
        assert_eq!(found[1], 1.);
        assert!((found[0] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn tracks_are_summed_and_scaled_only_past_full_scale() {
        let loud = vec![1f32; 40];
        let alone = bars(&[&loud], 4.);
        let together = bars(&[&loud, &loud], 4.);
        assert_eq!(alone, together);
        assert!(bars(&[&[0f32; 40]], 4.).iter().all(|bar| *bar == 0.));
    }

    #[test]
    fn only_voice_tracks_count() {
        assert!(is_voice("voice"));
        assert!(is_voice("main:voice"));
        assert!(!is_voice("application"));
    }
}
