//! Scales pictures down with a triangle filter, to the same bytes as the `image` crate's `resize`. It lives here
//! because every frame of an animated picture goes through it and this crate is built for speed.

/// The source pixels an output pixel is made of along one side: where they start, and their weights.
fn weigh(out: usize, ratio: f32, side: usize, weights: &mut Vec<f32>) -> usize {
    let spread = ratio.max(1.);
    let at = (out as f32 + 0.5) * ratio;
    let first = ((at - spread).floor() as i64).clamp(0, side as i64 - 1);
    let last = ((at + spread).ceil() as i64).clamp(first + 1, side as i64);
    let centre = at - 0.5;
    weights.clear();
    weights.extend((first..last).map(|index| {
        let far = ((index as f32 - centre) / spread).abs();
        if far < 1. { 1. - far } else { 0. }
    }));
    let sum = weights.iter().fold(0., |sum, weight| sum + weight);
    for weight in weights {
        *weight /= sum;
    }
    first as usize
}

/// Multiplies the colours of RGBA pixels by their alpha. Returns whether any pixel was not opaque.
pub fn premultiply(pixels: &mut [u8]) -> bool {
    let mut clear = false;
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha < 255 {
            clear = true;
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
    }
    clear
}

/// From here on an `f32` has no fraction, so adding it rounds to a whole number, which its lowest bits then hold.
const WHOLE: f32 = 8_388_608.;

/// A sum of weighted bytes as a byte, halves up.
fn byte(sum: f32) -> u32 {
    // This rounds halves to even: those that went down go up.
    let near = (sum + WHOLE) - WHOLE;
    let near = if sum - near >= 0.5 { near + 1. } else { near };
    (near.min(255.) + WHOLE).to_bits() & 255
}

fn add(sum: [f32; 4], pixel: [u8; 4], weight: f32) -> [f32; 4] {
    std::array::from_fn(|channel| sum[channel] + f32::from(pixel[channel]) * weight)
}

/// `src`, premultiplied RGBA of `from`, scaled down to `to`. `clear` gives the colours back straight. `None` when the
/// sizes do not fit the bytes or a side would grow.
pub fn scale_down(src: &[u8], from: (u32, u32), to: (u32, u32), clear: bool) -> Option<Vec<u8>> {
    let [width, height, new_width, new_height] = [from.0, from.1, to.0, to.1].map(|side| side as usize);
    let line = width.checked_mul(4)?;
    if new_width == 0
        || new_height == 0
        || new_width > width
        || new_height > height
        || line.checked_mul(height) != Some(src.len())
    {
        return None;
    }
    let across = width as f32 / new_width as f32;
    let down = height as f32 / new_height as f32;
    let mut weights = Vec::new();
    // Every column's weights in one list, and per column where its pixels and its weights start.
    let mut column_weights = Vec::new();
    let columns: Vec<(usize, usize, usize)> = (0..new_width)
        .map(|x| {
            let first = weigh(x, across, width, &mut weights);
            let start = column_weights.len();
            column_weights.extend_from_slice(&weights);
            (first, start, column_weights.len())
        })
        .collect();
    let mut sums = vec![[0f32; 4]; width];
    let mut out = vec![0u8; new_width * new_height * 4];
    for (y, out) in out.chunks_exact_mut(new_width * 4).enumerate() {
        let first = weigh(y, down, height, &mut weights);
        let mut rows = src[first * line..(first + weights.len()) * line].chunks_exact(line);
        sums.fill([0.; 4]);
        let (fours, rest) = weights.as_chunks::<4>();
        for four in fours {
            let [a, b, c, d] = [(); 4].map(|()| rows.next().unwrap_or_default().as_chunks::<4>().0);
            for ((((sum, a), b), c), d) in sums.iter_mut().zip(a).zip(b).zip(c).zip(d) {
                *sum = add(add(add(add(*sum, *a, four[0]), *b, four[1]), *c, four[2]), *d, four[3]);
            }
        }
        for (weight, row) in rest.iter().zip(rows) {
            for (sum, pixel) in sums.iter_mut().zip(row.as_chunks::<4>().0) {
                *sum = add(*sum, *pixel, *weight);
            }
        }
        for (pixel, (first, start, end)) in out.as_chunks_mut::<4>().0.iter_mut().zip(&columns) {
            let mut sum = [0f32; 4];
            for (part, weight) in sums[*first..].iter().zip(&column_weights[*start..*end]) {
                sum = std::array::from_fn(|channel| sum[channel] + part[channel] * weight);
            }
            let mut bytes = sum.map(byte);
            let alpha = bytes[3];
            if clear && alpha > 0 && alpha < 255 {
                for channel in &mut bytes[..3] {
                    *channel = ((*channel * 255 + alpha / 2) / alpha).min(255);
                }
            }
            *pixel = bytes.map(|value| value as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_picture_stays_flat_and_sizes_that_do_not_fit_are_refused() {
        let src = [200u8; 64];
        assert_eq!(scale_down(&src, (4, 4), (2, 3), false), Some(vec![200; 24]));
        assert_eq!(scale_down(&src, (4, 4), (4, 4), false), Some(src.to_vec()));
        assert_eq!(scale_down(&src, (4, 5), (2, 2), false), None);
        assert_eq!(scale_down(&src, (4, 4), (8, 4), false), None);
        assert_eq!(scale_down(&src, (4, 4), (0, 4), false), None);
        assert_eq!(scale_down(&[], (0, 0), (0, 0), false), None);
    }

    #[test]
    fn halves_round_up() {
        assert_eq!([0., 0.49, 0.5, 1.5, 2.5, 254.5, 255.3].map(byte), [0, 0, 1, 2, 3, 255, 255]);
    }
}
