// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pictures a merge request changes, made ready to be drawn away from the interface: decoded, and
//! no larger than they show. A full-size one stops the scroll while the window hands it to the system.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use gpui_kit::{Image, ImageFormat, RenderImage, SvgRenderer};
use image::{Frame, RgbaImage, imageops};

/// Twice what a picture takes at most on the sheet, for the screens of high density.
const MAX_WIDTH: u32 = 1800;
const MAX_HEIGHT: u32 = 840;

/// What a picture must measure to fit, none when it already does.
fn reduced((width, height): (u32, u32)) -> Option<(u32, u32)> {
    let ratio = f64::min(
        f64::from(MAX_WIDTH) / f64::from(width),
        f64::from(MAX_HEIGHT) / f64::from(height),
    );
    let side = |length: u32| ((f64::from(length) * ratio).round() as u32).max(1);
    (ratio < 1.0).then(|| (side(width), side(height)))
}

/// Slow: never on the thread of the interface.
pub fn ready(encoded: &str, format: ImageFormat, renderer: SvgRenderer) -> Option<Arc<RenderImage>> {
    let bytes = STANDARD.decode(encoded).ok()?;
    let picture = Image::from_bytes(format, bytes).to_image_data(renderer).ok()?;
    // Each frame of an animation would have to be reduced, and its delay kept.
    if picture.frame_count() > 1 {
        return Some(picture);
    }
    let size = picture.size(0);
    let size = (u32::try_from(size.width.0).ok()?, u32::try_from(size.height.0).ok()?);
    let Some((width, height)) = reduced(size) else {
        return Some(picture);
    };
    let whole = RgbaImage::from_raw(size.0, size.1, picture.as_bytes(0)?.to_vec())?;
    let small = imageops::thumbnail(&whole, width, height);
    Some(Arc::new(RenderImage::new(vec![Frame::new(small)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_keeps_its_shape_and_is_never_enlarged() {
        assert_eq!(reduced((3600, 1000)), Some((1800, 500)));
        assert_eq!(reduced((1000, 8400)), Some((100, 840)));
        assert_eq!(reduced((90_000, 10)), Some((1800, 1)), "never empty");
        assert_eq!(reduced((1800, 840)), None);
    }

    #[test]
    fn a_large_picture_is_handed_over_reduced() {
        let mut encoded = Vec::new();
        let mut encoder = png::Encoder::new(&mut encoded, 3600, 1200);
        encoder.set_color(png::ColorType::Grayscale);
        let mut writer = encoder.write_header().expect("a header");
        writer.write_image_data(&vec![120; 3600 * 1200]).expect("the pixels");
        writer.finish().expect("a picture");
        let renderer = SvgRenderer::new(Arc::new(()));
        let picture = ready(&STANDARD.encode(encoded), ImageFormat::Png, renderer.clone()).expect("a picture");
        assert_eq!((picture.size(0).width.0, picture.size(0).height.0), (1800, 600));
        assert!(ready("not a picture", ImageFormat::Png, renderer).is_none());
    }
}
