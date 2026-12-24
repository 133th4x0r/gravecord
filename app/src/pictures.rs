//! Reads picture files, still lossy WebP ones with the decoder of `dc_media::webp`. It gives the same pixels as the
//! `image` crate in less than half the time, and leaves everything else to that crate.

use image::{DynamicImage, RgbaImage};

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
