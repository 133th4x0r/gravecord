//! Reads picture files, still lossy WebP ones with the decoder of `dc_media::webp`, and scales pictures with
//! `dc_media::scale`. Both give the same pixels as the `image` crate in less than half the time. Everything else is left
//! to that crate.

use dc_media::scale::{self, Filter};
use image::{
    DynamicImage, RgbaImage,
    imageops::{self, FilterType},
};

/// The pixels of a WebP file, or `None` when the `image` crate has to read it.
fn still_webp(bytes: &[u8]) -> Option<RgbaImage> {
    // Without SSE2 it is not faster.
    if !cfg!(target_arch = "x86_64") {
        return None;
    }
    let picture = dc_media::webp::decode(bytes)?;
    RgbaImage::from_raw(picture.width, picture.height, picture.rgba)
}

/// Lets the pictures that gpui decodes itself go the same way.
pub(crate) fn init() {
    gpui::set_still_webp_decoder(still_webp);
}

/// The picture in a file of any format the app reads, not turned by what its EXIF data says.
pub(crate) fn load(bytes: &[u8]) -> Option<DynamicImage> {
    match still_webp(bytes) {
        Some(picture) => Some(picture.into()),
        None => image::load_from_memory(bytes).ok(),
    }
}

/// `picture` scaled to `width` by `height`.
pub(crate) fn resize(picture: &RgbaImage, width: u32, height: u32, filter: Filter) -> RgbaImage {
    scale::resize(picture, picture.dimensions(), (width, height), filter)
        .and_then(|pixels| RgbaImage::from_raw(width, height, pixels))
        .unwrap_or_else(|| imageops::resize(picture, width, height, theirs(filter)))
}

/// [`resize`] for a picture as it was read. The result has alpha, unless the file has one channel or more than eight
/// bits.
pub(crate) fn resize_read(picture: DynamicImage, width: u32, height: u32, filter: Filter) -> DynamicImage {
    match picture {
        DynamicImage::ImageRgb8(_) | DynamicImage::ImageRgba8(_) => {
            resize(&picture.into_rgba8(), width, height, filter).into()
        }
        _ => picture.resize_exact(width, height, theirs(filter)),
    }
}

fn theirs(filter: Filter) -> FilterType {
    match filter {
        Filter::Triangle => FilterType::Triangle,
        Filter::CatmullRom => FilterType::CatmullRom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageDecoder as _;
    use std::sync::Arc;

    const STILL: &[u8] = include_bytes!("pictures/still.webp");
    /// The same with EXIF data that asks for a quarter turn.
    const TURNED: &[u8] = include_bytes!("pictures/turned.webp");

    #[test]
    fn pictures_are_the_same_as_from_the_image_crate() {
        for bytes in [STILL, TURNED] {
            assert_eq!(still_webp(bytes).is_some(), cfg!(target_arch = "x86_64"));
            let theirs = image::load_from_memory(bytes).unwrap().into_rgba8();
            assert!(load(bytes).unwrap().into_rgba8() == theirs);
        }
        assert!(load(&STILL[..40]).is_none());
        assert!(load(b"").is_none());
    }

    #[test]
    fn pictures_scale_to_the_same_pixels_as_with_the_image_crate() {
        let picture = image::load_from_memory(STILL).unwrap();
        for filter in [Filter::Triangle, Filter::CatmullRom] {
            for (width, height) in [(7, 9), (40, 40), (90, 31)] {
                let wanted = picture.resize_exact(width, height, theirs(filter)).into_rgba8();
                assert!(resize(&picture.to_rgba8(), width, height, filter) == wanted);
                for kind in [picture.clone(), picture.to_rgb8().into(), picture.to_luma8().into()] {
                    let wanted = kind.resize_exact(width, height, theirs(filter)).into_rgba8();
                    assert!(resize_read(kind, width, height, filter).into_rgba8() == wanted);
                }
            }
        }
    }

    #[test]
    fn gpui_shows_the_same_picture_turned_and_scaled() {
        init();
        for bytes in [STILL, TURNED] {
            let mut decoder = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(bytes)).unwrap();
            let orientation = decoder.orientation().unwrap();
            let mut theirs = DynamicImage::from_decoder(decoder).unwrap();
            theirs.apply_orientation(orientation);
            for side in [None, Some((16, false))] {
                let shown = gpui::Image::from_bytes(gpui::ImageFormat::Webp, bytes.to_vec())
                    .to_image_data_max_side(gpui::SvgRenderer::new(Arc::new(())), side)
                    .unwrap();
                let size = shown.size(0);
                let (width, height) = (size.width.0 as u32, size.height.0 as u32);
                assert_eq!(width < height, bytes == TURNED);
                let mut wanted = if side.is_some() {
                    theirs.resize_exact(width, height, image::imageops::FilterType::Triangle).into_rgba8()
                } else {
                    theirs.to_rgba8()
                };
                for pixel in wanted.pixels_mut() {
                    pixel.0.swap(0, 2);
                }
                assert!(shown.as_bytes(0).unwrap() == wanted.as_raw().as_slice(), "{side:?}");
            }
        }
    }
}
