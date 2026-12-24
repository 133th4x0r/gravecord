//! The inner loops of scaling and colour conversion with AVX2. They are written out because the compiler makes no use of
//! such instructions in a build whose last crate is compiled for size. Each gives exactly what the plain loop beside its
//! caller gives, which is also what runs on processors without AVX2.
#![allow(unsafe_code)]

use std::arch::x86_64::*;

/// Proof that the processor has AVX2.
#[derive(Clone, Copy)]
pub(crate) struct Avx2(());

impl Avx2 {
    pub fn new() -> Option<Self> {
        is_x86_feature_detected!("avx2").then_some(Self(()))
    }

    /// `total[i]` is the sum of `rows[_][i] * weight`, over `weights.len()` rows of `line` bytes that follow each other
    /// in `rows`.
    pub fn add_rows(self, total: &mut [f32], rows: &[u8], weights: &[f32]) {
        let line = total.len();
        assert_eq!(rows.len(), line * weights.len());
        // SAFETY: `self` shows that there is AVX2.
        unsafe { add_rows(total, rows, weights) }
        let done = line & !15;
        for (at, total) in total.iter_mut().enumerate().skip(done) {
            *total = weights
                .iter()
                .enumerate()
                .fold(0., |sum, (row, weight)| sum + f32::from(rows[row * line + at]) * weight);
        }
    }

    /// Each pixel of `out` is the sum of the pixels of `line` from its first one on, by its weights, rounded.
    pub fn add_columns(
        self,
        out: &mut [[u8; 4]],
        line: &[[f32; 4]],
        columns: &[(usize, usize, usize)],
        weights: &[f32],
    ) {
        // SAFETY: as above.
        unsafe { add_columns(out, line, columns, weights) }
    }

    /// Blends two rows of Cb and Cr pairs 3:1. Returns how many pairs are done.
    pub fn blend_pairs(self, cb: &mut [i16], cr: &mut [i16], near: &[u8], far: &[u8]) -> usize {
        // SAFETY: as above.
        unsafe { blend_pairs(cb, cr, near, far) }
    }

    /// Blends two rows of one plane 3:1. Returns how many samples are done.
    pub fn blend_plane(self, out: &mut [i16], near: &[u8], far: &[u8]) -> usize {
        // SAFETY: as above.
        unsafe { blend_plane(out, near, far) }
    }

    /// Two values for each sample of `line` between its first and its last. Returns how many samples are done.
    pub fn across(self, line: &[i16], wide: &mut [i16], centred: bool) -> usize {
        // SAFETY: as above.
        unsafe { across(line, wide, centred) }
    }

    /// Colours of a row: `matrix` is black, luma, Cr in red, Cb in blue, Cb in green, Cr in green. Returns how many
    /// pixels are done.
    pub fn colours(self, out: &mut [u8], luma: &[u8], cb: &[i16], cr: &[i16], matrix: [i32; 6]) -> usize {
        // SAFETY: as above.
        unsafe { colours(out, luma, cb, cr, matrix) }
    }

    /// `kept[i]` is `(sum of rows[_][i] * weight + 8) / 16 - 32768`, over the rows of `kept.len()` bytes that follow
    /// each other in `rows`. Returns how many are done.
    pub fn average_rows(self, kept: &mut [i16], rows: &[u8], weights: &[i16]) -> usize {
        assert_eq!(rows.len(), kept.len() * weights.len());
        // SAFETY: as above.
        unsafe { average_rows(kept, rows, weights) }
    }

    /// One pixel of [`average_rows`]' result from the pixels of `kept` by pairs of weights.
    pub fn average_columns(
        self,
        out: &mut [[u8; 4]],
        kept: &[i16],
        columns: &[(usize, usize, usize)],
        pairs: &[[i16; 2]],
    ) {
        // SAFETY: as above.
        unsafe { average_columns(out, kept, columns, pairs) }
    }
}

#[inline]
#[target_feature(enable = "avx2")]
fn load(samples: &[i16; 16]) -> __m256i {
    // SAFETY: the reference is good for reading 32 bytes, and this load needs no alignment.
    unsafe { _mm256_loadu_si256(samples.as_ptr().cast()) }
}

#[inline]
#[target_feature(enable = "avx2")]
fn store(samples: &mut [i16; 16], value: __m256i) {
    // SAFETY: the reference is good for writing 32 bytes, and this store needs no alignment.
    unsafe { _mm256_storeu_si256(samples.as_mut_ptr().cast(), value) }
}

/// Sixteen bytes as sixteen numbers.
#[inline]
#[target_feature(enable = "avx2")]
fn widen(bytes: &[u8; 16]) -> __m256i {
    // SAFETY: the reference is good for reading 16 bytes, and this load needs no alignment.
    _mm256_cvtepu8_epi16(unsafe { _mm_loadu_si128(bytes.as_ptr().cast()) })
}

/// The first and the second of two numbers, over and over.
#[inline]
#[target_feature(enable = "avx2")]
fn pairs_of(first: i32, second: i32) -> __m256i {
    _mm256_set1_epi32(second << 16 | first & 0xffff)
}

#[target_feature(enable = "avx2")]
fn add_rows(total: &mut [f32], rows: &[u8], weights: &[f32]) {
    let line = total.len();
    for (block, total) in total.as_chunks_mut::<16>().0.iter_mut().enumerate() {
        let mut low = _mm256_setzero_ps();
        let mut high = _mm256_setzero_ps();
        for (row, weight) in weights.iter().enumerate() {
            let Some(bytes) = rows[row * line + block * 16..].first_chunk::<16>() else { return };
            // SAFETY: the reference is good for reading 16 bytes, and this load needs no alignment.
            let bytes = unsafe { _mm_loadu_si128(bytes.as_ptr().cast()) };
            let weight = _mm256_set1_ps(*weight);
            let first = _mm256_cvtepi32_ps(_mm256_cvtepu8_epi32(bytes));
            let second = _mm256_cvtepi32_ps(_mm256_cvtepu8_epi32(_mm_srli_si128::<8>(bytes)));
            low = _mm256_add_ps(low, _mm256_mul_ps(first, weight));
            high = _mm256_add_ps(high, _mm256_mul_ps(second, weight));
        }
        // SAFETY: the array has sixteen numbers, and these stores need no alignment.
        unsafe {
            _mm256_storeu_ps(total.as_mut_ptr(), low);
            _mm256_storeu_ps(total.as_mut_ptr().add(8), high);
        }
    }
}

#[target_feature(enable = "avx2")]
fn add_columns(out: &mut [[u8; 4]], line: &[[f32; 4]], columns: &[(usize, usize, usize)], weights: &[f32]) {
    let half = _mm_set1_ps(0.5);
    for (out, (first, start, end)) in out.iter_mut().zip(columns) {
        let mut sum = _mm_setzero_ps();
        for (pixel, weight) in line[*first..].iter().zip(&weights[*start..*end]) {
            // SAFETY: the reference is good for reading four numbers, and this load needs no alignment.
            let pixel = unsafe { _mm_loadu_ps(pixel.as_ptr()) };
            sum = _mm_add_ps(sum, _mm_mul_ps(pixel, _mm_set1_ps(*weight)));
        }
        let sum = _mm_min_ps(_mm_max_ps(sum, _mm_setzero_ps()), _mm_set1_ps(255.));
        let whole = _mm_cvttps_epi32(sum);
        let up = _mm_cmpge_ps(_mm_sub_ps(sum, _mm_cvtepi32_ps(whole)), half);
        let whole = _mm_sub_epi32(whole, _mm_castps_si128(up));
        *out = pack(whole);
    }
}

/// Four numbers as bytes.
#[inline]
#[target_feature(enable = "avx2")]
fn pack(four: __m128i) -> [u8; 4] {
    let words = _mm_packs_epi32(four, four);
    _mm_cvtsi128_si32(_mm_packus_epi16(words, words)).to_le_bytes()
}

#[target_feature(enable = "avx2")]
fn blend_pairs(cb: &mut [i16], cr: &mut [i16], near: &[u8], far: &[u8]) -> usize {
    let mut done = 0;
    let rows = near.as_chunks::<32>().0.iter().zip(far.as_chunks::<32>().0);
    let out = cb.as_chunks_mut::<16>().0.iter_mut().zip(cr.as_chunks_mut::<16>().0);
    for ((cb, cr), (near, far)) in out.zip(rows) {
        // SAFETY: the references are good for reading 32 bytes, and these loads need no alignment.
        let [near, far] = [near, far].map(|row| unsafe { _mm256_loadu_si256(row.as_ptr().cast()) });
        let low = _mm256_set1_epi16(255);
        let blend = |near: __m256i, far: __m256i| {
            _mm256_add_epi16(_mm256_add_epi16(near, _mm256_add_epi16(near, near)), far)
        };
        store(cb, blend(_mm256_and_si256(near, low), _mm256_and_si256(far, low)));
        store(cr, blend(_mm256_srli_epi16::<8>(near), _mm256_srli_epi16::<8>(far)));
        done += 16;
    }
    done
}

#[target_feature(enable = "avx2")]
fn blend_plane(out: &mut [i16], near: &[u8], far: &[u8]) -> usize {
    let mut done = 0;
    let rows = near.as_chunks::<16>().0.iter().zip(far.as_chunks::<16>().0);
    for (out, (near, far)) in out.as_chunks_mut::<16>().0.iter_mut().zip(rows) {
        let near = widen(near);
        store(out, _mm256_add_epi16(_mm256_add_epi16(near, _mm256_add_epi16(near, near)), widen(far)));
        done += 16;
    }
    done
}

#[target_feature(enable = "avx2")]
fn across(line: &[i16], wide: &mut [i16], centred: bool) -> usize {
    let mut done = 0;
    let centre = _mm256_set1_epi16(2048);
    for pair in wide.as_chunks_mut::<32>().0 {
        let Some([before, here, next]) = line.get(done..done + 18).map(|near| {
            [0, 1, 2].map(|at| near[at..].first_chunk::<16>().map_or(_mm256_setzero_si256(), |samples| load(samples)))
        }) else {
            break;
        };
        let twice = _mm256_add_epi16(here, here);
        let (even, odd) = if centred {
            let thrice = _mm256_sub_epi16(_mm256_add_epi16(twice, here), centre);
            (_mm256_add_epi16(thrice, before), _mm256_add_epi16(thrice, next))
        } else {
            let less = _mm256_sub_epi16(twice, centre);
            (_mm256_add_epi16(less, twice), _mm256_add_epi16(less, _mm256_add_epi16(next, next)))
        };
        let (low, high) = (_mm256_unpacklo_epi16(even, odd), _mm256_unpackhi_epi16(even, odd));
        let ([first, second], _) = pair.as_chunks_mut::<16>() else { break };
        store(first, _mm256_permute2x128_si256::<0x20>(low, high));
        store(second, _mm256_permute2x128_si256::<0x31>(low, high));
        done += 16;
    }
    done
}

#[target_feature(enable = "avx2")]
fn colours(out: &mut [u8], luma: &[u8], cb: &[i16], cr: &[i16], matrix: [i32; 6]) -> usize {
    let [black, scale, red, blue, green_cb, green_cr] = matrix;
    // A factor that does not fit 16 bits goes in as two halves of it, each times the same sample.
    let halves = |factor: i32| pairs_of(factor / 2, factor - factor / 2);
    let (scale, red, blue) = (pairs_of(scale, 1 << 13), halves(red), halves(blue));
    let green = pairs_of(green_cb, green_cr);
    let (black, one) = (_mm256_set1_epi16(black as i16), _mm256_set1_epi16(1));
    let (none, most) = (_mm256_setzero_si256(), _mm256_set1_epi16(255));
    let alpha = _mm256_slli_epi16::<8>(most);
    let part = |a: __m256i, b: __m256i, factors: __m256i| {
        [_mm256_unpacklo_epi16(a, b), _mm256_unpackhi_epi16(a, b)]
            .map(|both| _mm256_srai_epi32::<4>(_mm256_madd_epi16(both, factors)))
    };
    let channel = |[low, high]: [__m256i; 2]| {
        let both = _mm256_packs_epi32(_mm256_srai_epi32::<14>(low), _mm256_srai_epi32::<14>(high));
        _mm256_min_epi16(_mm256_max_epi16(both, none), most)
    };
    let mut done = 0;
    let samples = luma.as_chunks::<16>().0.iter().zip(cb.as_chunks::<16>().0).zip(cr.as_chunks::<16>().0);
    for (out, ((luma, cb), cr)) in out.as_chunks_mut::<64>().0.iter_mut().zip(samples) {
        let (cb, cr) = (load(cb), load(cr));
        let luma = _mm256_sub_epi16(widen(luma), black);
        let low = _mm256_madd_epi16(_mm256_unpacklo_epi16(luma, one), scale);
        let high = _mm256_madd_epi16(_mm256_unpackhi_epi16(luma, one), scale);
        let more = |[a, b]: [__m256i; 2]| [_mm256_add_epi32(low, a), _mm256_add_epi32(high, b)];
        let less = |[a, b]: [__m256i; 2]| [_mm256_sub_epi32(low, a), _mm256_sub_epi32(high, b)];
        let red = channel(more(part(cr, cr, red)));
        let green = channel(less(part(cb, cr, green)));
        let blue = channel(more(part(cb, cb, blue)));
        let blue_green = _mm256_or_si256(blue, _mm256_slli_epi16::<8>(green));
        let red_alpha = _mm256_or_si256(red, alpha);
        let low = _mm256_unpacklo_epi16(blue_green, red_alpha);
        let high = _mm256_unpackhi_epi16(blue_green, red_alpha);
        // SAFETY: the array has 64 bytes, and these stores need no alignment.
        unsafe {
            _mm256_storeu_si256(out.as_mut_ptr().cast(), _mm256_permute2x128_si256::<0x20>(low, high));
            _mm256_storeu_si256(out.as_mut_ptr().add(32).cast(), _mm256_permute2x128_si256::<0x31>(low, high));
        }
        done += 16;
    }
    done
}

#[target_feature(enable = "avx2")]
fn average_rows(kept: &mut [i16], rows: &[u8], weights: &[i16]) -> usize {
    let line = kept.len();
    let mut done = 0;
    // Half a sixteenth, and what is taken off so that it fits 16 bits.
    let round = _mm256_set1_epi32(8 - (32768 << 4));
    let (pairs, last) = weights.as_chunks::<2>();
    for kept in kept.as_chunks_mut::<16>().0 {
        let row = |row: usize| {
            rows[row * line + done..].first_chunk::<16>().map_or(_mm256_setzero_si256(), |bytes| widen(bytes))
        };
        let (mut low, mut high) = (round, round);
        let mut add = |a: __m256i, b: __m256i, factors: __m256i| {
            low = _mm256_add_epi32(low, _mm256_madd_epi16(_mm256_unpacklo_epi16(a, b), factors));
            high = _mm256_add_epi32(high, _mm256_madd_epi16(_mm256_unpackhi_epi16(a, b), factors));
        };
        for (at, [a, b]) in pairs.iter().enumerate() {
            add(row(at * 2), row(at * 2 + 1), pairs_of(i32::from(*a), i32::from(*b)));
        }
        if let [weight] = last {
            add(row(pairs.len() * 2), _mm256_setzero_si256(), pairs_of(i32::from(*weight), 0));
        }
        store(kept, _mm256_packs_epi32(_mm256_srai_epi32::<4>(low), _mm256_srai_epi32::<4>(high)));
        done += 16;
    }
    done
}

#[target_feature(enable = "avx2")]
fn average_columns(out: &mut [[u8; 4]], kept: &[i16], columns: &[(usize, usize, usize)], pairs: &[[i16; 2]]) {
    // Half of the last place, and what `average_rows` took off, times the sum of the weights, 4096.
    let start = _mm_set1_epi32((32768 << 12) + (1 << 19));
    for (out, (first, from, to)) in out.iter_mut().zip(columns) {
        let mut sum = start;
        for (pixels, [a, b]) in kept[*first..].as_chunks::<8>().0.iter().zip(&pairs[*from..*to]) {
            // SAFETY: the reference is good for reading 16 bytes, and this load needs no alignment.
            let pixels = unsafe { _mm_loadu_si128(pixels.as_ptr().cast()) };
            let both = _mm_unpacklo_epi16(pixels, _mm_srli_si128::<8>(pixels));
            let factors = _mm_set1_epi32(i32::from(*b) << 16 | i32::from(*a) & 0xffff);
            sum = _mm_add_epi32(sum, _mm_madd_epi16(both, factors));
        }
        *out = pack(_mm_srai_epi32::<20>(sum));
    }
}
