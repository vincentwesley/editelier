//! Carousel slides (D27, PLAN M4): numbered 4:5 slides at 1080x1350, one per photo, or a seamless
//! panorama split: one wide picture cut into N consecutive slides with no gaps or overlaps. Pure
//! RGBA8 maths, no GPU; the shell renders the pictures and encodes the slides.

use crate::{Error, Result};
use image::RgbaImage;
use image::imageops::{self, FilterType};

/// Slide size in pixels (Instagram's 4:5 portrait).
pub const SLIDE: (u32, u32) = (1080, 1350);

/// Most slides one carousel takes (Instagram's limit).
pub const MAX_SLIDES: u32 = 20;

fn check(rgba: &[u8], (w, h): (u32, u32)) -> Result<()> {
    if w == 0 || h == 0 || rgba.len() as u64 != u64::from(w) * u64::from(h) * 4 {
        return Err(Error::Codec("picture buffer has the wrong size".into()));
    }
    Ok(())
}

/// The largest rectangle of aspect `aw:ah` centred in a `w`x`h` picture, in whole pixels:
/// `(x, y, width, height)`. An empty picture or aspect gives the whole picture.
pub fn centred_region((w, h): (u32, u32), (aw, ah): (u32, u32)) -> (u32, u32, u32, u32) {
    if w == 0 || h == 0 || aw == 0 || ah == 0 {
        return (0, 0, w, h);
    }
    let (w64, h64, aw, ah) = (u64::from(w), u64::from(h), u64::from(aw), u64::from(ah));
    let (rw, rh) = if w64 * ah >= h64 * aw {
        ((h64 * aw / ah).clamp(1, w64), h64)
    } else {
        (w64, (w64 * ah / aw).clamp(1, h64))
    };
    let (rw, rh) = (rw as u32, rh as u32);
    ((w - rw) / 2, (h - rh) / 2, rw, rh)
}

/// Rows `y..y+ch` and columns `x..x+cw` of a `w`-wide RGBA8 picture.
fn crop(rgba: &[u8], w: u32, (x, y, cw, ch): (u32, u32, u32, u32)) -> Vec<u8> {
    let (w, x, cw) = (w as usize * 4, x as usize * 4, cw as usize * 4);
    (y as usize..(y + ch) as usize)
        .flat_map(|r| &rgba[r * w + x..r * w + x + cw])
        .copied()
        .collect()
}

/// Largest picture side [`scale`] makes (the panorama strip is at most 20 x 1080 wide).
pub const MAX_SCALED_SIDE: u32 = SLIDE.0 * MAX_SLIDES;

/// Scales an RGBA8 picture (Lanczos3); returns it unchanged when the size already matches.
pub fn scale(rgba: Vec<u8>, (w, h): (u32, u32), to: (u32, u32)) -> Result<Vec<u8>> {
    check(&rgba, (w, h))?;
    if (w, h) == to {
        return Ok(rgba);
    }
    if to.0 == 0 || to.1 == 0 || to.0.max(to.1) > MAX_SCALED_SIDE {
        return Err(Error::Codec("that picture size is out of range".into()));
    }
    let img = RgbaImage::from_raw(w, h, rgba)
        .ok_or_else(|| Error::Codec("picture buffer has the wrong size".into()))?;
    Ok(imageops::resize(&img, to.0, to.1, FilterType::Lanczos3).into_raw())
}

/// Cuts a picture whose width is a multiple of `n` into `n` side-by-side slices, left to right.
/// Pixel-exact: putting the slices back side by side gives the picture again.
pub fn slice(rgba: &[u8], (w, h): (u32, u32), n: u32) -> Result<Vec<Vec<u8>>> {
    check(rgba, (w, h))?;
    if !(1..=MAX_SLIDES).contains(&n) || w % n != 0 {
        return Err(Error::Codec(format!(
            "can't cut {w} pixels into {n} equal slides"
        )));
    }
    let sw = w / n;
    Ok((0..n).map(|i| crop(rgba, w, (i * sw, 0, sw, h))).collect())
}

/// One photo as a slide: its largest centred 4:5 region, scaled to [`SLIDE`].
pub fn photo_slide(rgba: &[u8], size: (u32, u32)) -> Result<Vec<u8>> {
    check(rgba, size)?;
    let r = centred_region(size, (4, 5));
    scale(crop(rgba, size.0, r), (r.2, r.3), SLIDE)
}

/// Seamless panorama split into `n` slides (2..=[`MAX_SLIDES`]): the largest centred region of
/// aspect `4n:5`, scaled once to `n * 1080` x 1350, then cut with [`slice`] (no gaps, no overlaps).
pub fn panorama(rgba: &[u8], size: (u32, u32), n: u32) -> Result<Vec<Vec<u8>>> {
    check(rgba, size)?;
    if !(2..=MAX_SLIDES).contains(&n) {
        return Err(Error::Codec(format!(
            "a panorama splits into 2 to {MAX_SLIDES} slides"
        )));
    }
    let r = centred_region(size, (4 * n, 5));
    let wide = (SLIDE.0 * n, SLIDE.1);
    slice(&scale(crop(rgba, size.0, r), (r.2, r.3), wide)?, wide, n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::still::{self, Encode};

    /// A picture where every pixel differs from its neighbours (catches off-by-one slicing).
    fn pattern((w, h): (u32, u32)) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [
                    (x % 251) as u8,
                    (y % 241) as u8,
                    ((x / 251 + y * 7) % 256) as u8,
                    255,
                ]
            })
            .collect()
    }

    /// Slices side by side, row by row.
    fn join(slides: &[Vec<u8>], (sw, h): (u32, u32)) -> Vec<u8> {
        let row = sw as usize * 4;
        (0..h as usize)
            .flat_map(|y| slides.iter().flat_map(move |s| &s[y * row..(y + 1) * row]))
            .copied()
            .collect()
    }

    #[test]
    fn centred_region_is_the_largest_of_its_shape() {
        assert_eq!(centred_region((4000, 1000), (12, 5)), (800, 0, 2400, 1000));
        assert_eq!(centred_region((1000, 1000), (4, 5)), (100, 0, 800, 1000));
        assert_eq!(centred_region((1080, 2000), (4, 5)), (0, 325, 1080, 1350));
        assert_eq!(centred_region((3, 1), (4, 5)), (1, 0, 1, 1));
    }

    /// A-QUAL-08: a panorama already at `n * 1080` x 1350 is cut pixel-exactly, and the slides
    /// survive lossless PNG: decoded and put side by side they equal the source.
    #[test]
    fn panorama_slices_rejoin_pixel_exactly_through_png() {
        for n in [2, 3, 5] {
            let size = (SLIDE.0 * n, SLIDE.1);
            let src = pattern(size);
            let slides = panorama(&src, size, n).unwrap();
            assert_eq!(slides.len(), n as usize);
            assert!(slides.iter().all(|s| s.len() == 1080 * 1350 * 4));
            assert!(
                join(&slides, SLIDE) == src,
                "{n} slides rejoin to the source"
            );
            let decoded: Vec<Vec<u8>> = slides
                .iter()
                .map(|s| {
                    let png = still::encode(s, SLIDE, Encode::Png).unwrap();
                    let d = image::load_from_memory(&png).unwrap().to_rgba8();
                    assert_eq!(d.dimensions(), SLIDE);
                    d.into_raw()
                })
                .collect();
            assert!(
                join(&decoded, SLIDE) == src,
                "{n} PNG slides rejoin to the source"
            );
        }
    }

    /// Any size: the slides rejoin to the scaled region exactly (no gap, no overlap, no seam).
    #[test]
    fn slicing_is_exact_for_any_width_multiple() {
        let size = (12, 3);
        let src = pattern(size);
        for n in [1, 2, 3, 4, 6, 12] {
            let s = slice(&src, size, n).unwrap();
            assert!(join(&s, (12 / n, 3)) == src, "{n}");
        }
        // An odd panorama: the region is scaled once, then cut; adjacent slides share no columns.
        let size = (3001, 997);
        let src = pattern(size);
        let s = panorama(&src, size, 3).unwrap();
        let wide = join(&s, SLIDE);
        assert_eq!(wide.len(), 3 * 1080 * 1350 * 4);
        assert_eq!(
            &wide[1080 * 4..1081 * 4],
            &s[1][..4],
            "slide 2 starts at column 1080"
        );
    }

    #[test]
    fn photo_slides_are_4_5_at_1080() {
        for size in [(4000, 3000), (1000, 3000), (8, 10), (1, 1)] {
            let s = photo_slide(&pattern(size), size).unwrap();
            assert_eq!(s.len(), 1080 * 1350 * 4, "{size:?}");
        }
    }

    #[test]
    fn bad_inputs_are_refused() {
        let ok = pattern((20, 10));
        assert!(slice(&ok, (20, 10), 3).is_err(), "not a multiple");
        assert!(slice(&ok, (20, 10), 0).is_err());
        assert!(slice(&ok, (20, 10), 21).is_err());
        assert!(slice(&ok[1..], (20, 10), 2).is_err(), "short buffer");
        assert!(slice(&[], (0, 0), 1).is_err());
        assert!(panorama(&ok, (20, 10), 1).is_err());
        assert!(panorama(&ok, (20, 10), MAX_SLIDES + 1).is_err());
        assert!(panorama(&ok, (21, 10), 2).is_err(), "size mismatch");
        assert!(photo_slide(&ok, (10, 10)).is_err());
        assert!(scale(ok.clone(), (20, 10), (0, 5)).is_err());
        assert!(scale(ok.clone(), (20, 10), (MAX_SCALED_SIDE + 1, 5)).is_err());
        assert!(scale(ok[4..].to_vec(), (20, 10), (5, 5)).is_err());
        assert_eq!(centred_region((0, 5), (4, 5)), (0, 0, 0, 5));
        assert_eq!(centred_region((10, 5), (0, 5)), (0, 0, 10, 5));
    }
}
