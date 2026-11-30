//! `.cube` LUTs on the GPU (D28): a process-wide registry of parsed LUTs by content hash (the
//! shell's LUT store fills it), and their texture form for `lut.wgsl` (3D `Rgba32Float` cube plus
//! an info texture holding the domains and the 1D shaper). Renderers cache the textures by hash.

use editelier_core::CubeLut;
use std::sync::{Arc, Mutex};

/// A LUT's key: the SHA-256 of its `.cube` bytes (core `LutRef::hash`, lowercase hex).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LutId(pub [u8; 32]);

impl LutId {
    /// From 64 lowercase hex digits; anything else is `None`.
    pub fn from_hex(s: &str) -> Option<Self> {
        let b = s.as_bytes();
        if b.len() != 64 || !b.iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        let nib = |c: u8| if c <= b'9' { c - b'0' } else { c - b'a' + 10 };
        let mut out = [0u8; 32];
        for (o, [hi, lo]) in out.iter_mut().zip(b.as_chunks::<2>().0) {
            *o = nib(*hi) << 4 | nib(*lo);
        }
        Some(LutId(out))
    }

    pub fn to_hex(self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

static LUTS: Mutex<Vec<(LutId, Arc<CubeLut>)>> = Mutex::new(Vec::new());

/// Makes `lut` available to every renderer under `id` (replaces nothing: same id, same bytes).
pub fn register_lut(id: LutId, lut: Arc<CubeLut>) {
    let mut l = LUTS.lock().unwrap_or_else(|e| e.into_inner());
    if !l.iter().any(|(k, _)| *k == id) {
        l.push((id, lut));
    }
}

/// Forgets `id` (removed from the store); renderers drop it from their caches on next use.
pub fn unregister_lut(id: LutId) {
    LUTS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(k, _)| *k != id);
}

/// The registered LUT `id`, if any.
pub fn registered_lut(id: LutId) -> Option<Arc<CubeLut>> {
    LUTS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(k, _)| *k == id)
        .map(|(_, l)| l.clone())
}

/// Width of the info texture (`LUT_INFO_W` in lut.wgsl).
pub(crate) const INFO_W: u32 = 4096;

/// Texture data for lut.wgsl: (cube size n, n³ RGBA f32 texels, info texture rows, info texels).
pub(crate) struct LutTexels {
    pub n: u32,
    pub cube: Vec<f32>,
    pub info_rows: u32,
    pub info: Vec<f32>,
}

/// The texture form of `lut`. A 1D-only file becomes its shaper plus a 2³ identity cube spanning
/// the shaper's output range (tetrahedral is exact on it), so the GPU always runs shaper -> 3D.
pub(crate) fn texels(lut: &CubeLut) -> LutTexels {
    let (shaper, cube) = match &lut.lut3d {
        Some(t) => (lut.shaper.as_ref(), Some(t)),
        None => (lut.lut1d.as_ref(), None),
    };
    let (n, data, (lo, hi)): (usize, Vec<[f32; 3]>, _) = match cube {
        Some(t) => (t.size(), t.data().to_vec(), t.domain()),
        None => {
            // Identity over the 1D table's outputs (2³: corners at the range ends).
            let vals = shaper.map_or(&[][..], |s| s.data());
            let mut lo = [0.0f32; 3];
            let mut hi = [1.0f32; 3];
            for c in 0..3 {
                lo[c] = vals.iter().map(|v| v[c]).fold(f32::INFINITY, f32::min);
                hi[c] = vals.iter().map(|v| v[c]).fold(f32::NEG_INFINITY, f32::max);
                if !(lo[c].is_finite() && hi[c].is_finite()) {
                    (lo[c], hi[c]) = (0.0, 1.0);
                }
                if hi[c] <= lo[c] {
                    hi[c] = lo[c] + 1.0;
                }
            }
            let corner = |i: usize, c: usize| if i & (1 << c) != 0 { hi[c] } else { lo[c] };
            let data = (0..8).map(|i| [corner(i, 0), corner(i, 1), corner(i, 2)]);
            (2, data.collect(), (lo, hi))
        }
    };
    let cube_texels = data.iter().flat_map(|v| [v[0], v[1], v[2], 1.0]).collect();
    let sn = shaper.map_or(0, |s| s.size());
    let info_rows = 1 + sn.div_ceil(INFO_W as usize) as u32;
    let mut info = vec![0.0f32; info_rows as usize * INFO_W as usize * 4];
    let (smin, smax) = shaper.map_or(([0.0; 3], [1.0; 3]), |s| s.domain());
    for (i, (v, a)) in [(smin, sn as f32), (smax, 0.0), (lo, 0.0), (hi, 0.0)]
        .into_iter()
        .enumerate()
    {
        info[i * 4..i * 4 + 4].copy_from_slice(&[v[0], v[1], v[2], a]);
    }
    if let Some(s) = shaper {
        let base = INFO_W as usize * 4;
        for (i, v) in s.data().iter().enumerate() {
            info[base + i * 4..base + i * 4 + 4].copy_from_slice(&[v[0], v[1], v[2], 1.0]);
        }
    }
    LutTexels {
        n: n as u32,
        cube: cube_texels,
        info_rows,
        info,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_round_trip_and_bad_ones_are_refused() {
        let h = "0123456789abcdef".repeat(4);
        assert_eq!(LutId::from_hex(&h).map(LutId::to_hex), Some(h.clone()));
        for bad in [&h[..63], &h.to_uppercase(), &format!("{}g", &h[..63]), ""] {
            assert_eq!(LutId::from_hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn one_d_only_luts_get_an_identity_cube_over_their_outputs() {
        let lut = editelier_core::parse_cube(b"LUT_1D_SIZE 2\n0 0.1 0\n1 0.9 2\n").unwrap();
        let t = texels(&lut);
        assert_eq!((t.n, t.cube.len(), t.info_rows), (2, 32, 2));
        // Shaper size in row 0's first alpha; 3D domain = the shaper's output range.
        assert_eq!(t.info[3], 2.0);
        assert_eq!(&t.info[8..11], &[0.0, 0.1, 0.0]);
        assert_eq!(&t.info[12..15], &[1.0, 0.9, 2.0]);
    }
}
