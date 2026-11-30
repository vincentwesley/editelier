//! Crop, straighten and pan/zoom in the compositor (D27): a framed clip's quad samples a rotated
//! window of the upright picture instead of all of it. The clip and grade passes stay untouched,
//! so a still is uploaded and graded once and its framing animates for free.

use editelier_core::{Framing, Window};

/// Byte offset of the crop words in a QuadU (after rect, tint, mode words, xf and pivot).
const AT: usize = 80;

/// The window of an upright `src`-sized slot picture for `framing` at pan/zoom progress `u`.
pub(crate) fn window((framing, u): &(Framing, f64), src: (u32, u32)) -> Window {
    framing.window(*u, src)
}

/// Writes window `w` of an upright `src`-sized picture into QuadU `u`: display uv =
/// `crop_c.xy + crop_m (corner - 0.5)`, i.e. `(centre + R(-angle) (corner - 0.5) size) / src`.
pub(crate) fn write(u: &mut [u8], w: &Window, src: (u32, u32)) {
    let (sw, sh) = (f64::from(src.0.max(1)), f64::from(src.1.max(1)));
    let (s, c) = (-w.angle).to_radians().sin_cos();
    let m = [
        c * w.size[0] / sw,
        -s * w.size[1] / sw,
        s * w.size[0] / sh,
        c * w.size[1] / sh,
    ];
    let words = [w.center[0] / sw, w.center[1] / sh, 1.0, 0.0];
    let f: Vec<u8> = m
        .iter()
        .chain(&words)
        .flat_map(|v| (*v as f32).to_le_bytes())
        .collect();
    u[AT..AT + 32].copy_from_slice(&f);
}
