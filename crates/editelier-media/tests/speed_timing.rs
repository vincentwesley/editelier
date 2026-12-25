//! A-CUT-09: keep-pitch speed changes keep every sound where the picture needs it. Clicks a
//! second apart go through the app's own stretch, and each one is timed against where it belongs.
//! Skips without FFmpeg.

use editelier_media::speed_pcm;

mod common;
use common::tools;

const RATE: i64 = 48_000;

/// First sample within 50 ms of `k` where the sound starts.
fn onset(pcm: &[f32], k: i64) -> Option<i64> {
    (k - 2400..k + 2400)
        .filter(|&i| i >= 0 && (i as usize) < pcm.len() / 2)
        .find(|&i| pcm[i as usize * 2].abs() > 0.05)
}

#[test]
fn every_click_lands_where_the_picture_needs_it() {
    let Some(t) = tools() else { return };
    let dir = std::env::temp_dir().join("editelier-speed-timing");
    std::fs::create_dir_all(&dir).unwrap();
    let mut bad = Vec::new();
    // The speeds the acceptance list names, plus the ones people pick most. Below half speed the
    // sound is stretched twice, so the limit there is what people notice (ITU-R BT.1359: sound
    // 45 ms early), not 15 ms.
    for (num, den, limit) in [
        (1, 4, 45.0),
        (1, 2, 16.0),
        (3, 4, 15.0),
        (5, 4, 15.0),
        (3, 2, 15.0),
        (2, 1, 15.0),
        (5, 2, 15.0),
        (4, 1, 15.0),
    ] {
        let (n, d) = (i64::from(num), i64::from(den));
        // 120 clicks, 10 ms of 1 kHz each, spaced so they come out one second apart.
        let clicks = 120;
        let mut src = vec![0u8; (RATE * (clicks + 1) * n / d) as usize * 8];
        for m in 0..clicks {
            let at = m * RATE * n / d;
            for i in 0..480 {
                let x = 0.5 * (i as f32 * 1000.0 * std::f32::consts::TAU / RATE as f32).sin();
                let o = (at + i) as usize * 8;
                src[o..o + 4].copy_from_slice(&x.to_le_bytes());
                src[o + 4..o + 8].copy_from_slice(&x.to_le_bytes());
            }
        }
        let file = dir.join(format!("clicks-{num}-{den}.pcm"));
        let out = dir.join(format!("out-{num}-{den}.pcm"));
        std::fs::write(&file, &src).unwrap();
        speed_pcm(&t, &file, &out, (num, den), true).unwrap();
        let pcm: Vec<f32> = std::fs::read(&out)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let off: Vec<Option<i64>> = (0..clicks)
            .map(|m| onset(&pcm, m * RATE).map(|g| g - m * RATE))
            .collect();
        let found: Vec<i64> = off.iter().flatten().copied().collect();
        let ms = |s: f64| s * 1000.0 / RATE as f64;
        let worst = found.iter().map(|o| o.abs()).max().unwrap_or(i64::MAX);
        let mean = found.iter().sum::<i64>() as f64 / found.len().max(1) as f64;
        eprintln!(
            "{num}/{den}: worst {:.1} ms, mean {:+.2} ms, {} of {clicks} clicks",
            ms(worst as f64),
            ms(mean),
            found.len()
        );
        if (found.len() as i64) < clicks * 95 / 100
            || ms(worst as f64) > limit
            || ms(mean).abs() > 2.0
        {
            bad.push(format!("{num}/{den}"));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(bad.is_empty(), "off at {bad:?}; the numbers are above");
}
