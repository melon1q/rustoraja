//! テスト用のステレオ信号

pub fn sine(freq: f64, amplitude: f64, frames: usize, rate: u32) -> Vec<f32> {
    (0..frames)
        .flat_map(|i| {
            let phase = 2.0 * std::f64::consts::PI * freq * i as f64 / f64::from(rate);
            [(amplitude * phase.sin()) as f32; 2]
        })
        .collect()
}

/// [-1, 1) の決定的なノイズ
pub fn noise(seed: u64, len: usize) -> Vec<f32> {
    let mut x = seed;
    (0..len)
        .map(|_| {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (x >> 40) as f32 / (1u32 << 23) as f32 - 1.0
        })
        .collect()
}

pub fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|v| v.to_bits()).collect()
}
