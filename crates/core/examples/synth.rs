use std::error::Error;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;

const SHAPES: &str = "regular, stationary, irregular, sparse, gaps, walk, zigzag, straight, duplicates, reversed or extreme";

fn main() -> Result<(), Box<dyn Error>> {
    let usage =
        format!("usage: synth <shape> <rows> <seed> <file.csv>, where the shape is {SHAPES}");
    let mut args = std::env::args().skip(1);
    let mut next = || args.next().ok_or(usage.as_str());
    let (shape, rows, seed) = (next()?, next()?.parse::<u64>()?, next()?.parse::<u64>()?);
    let path: PathBuf = next()?.into();
    if !SHAPES.split([',', ' ']).any(|name| name == shape) {
        return Err(usage.into());
    }

    let mut out = BufWriter::with_capacity(1 << 20, File::create(path)?);
    writeln!(out, "time_ms,east_m,north_m,altitude_m,speed_mps")?;
    let mut random = SplitMix(seed);
    let mut time = 0_i64;
    let mut at = [0.0, 0.0, 50.0];
    for ordinal in 0..rows {
        let row = if shape == "reversed" {
            rows - 1 - ordinal
        } else {
            ordinal
        };
        let angle = row as f64 * 0.01;
        let jitter = |random: &mut SplitMix, size: f64| (random.share() - 0.5) * size;
        match shape.as_str() {
            "stationary" => {
                let is_moving = row % 20_000 < 500;
                at[0] += if is_moving { 0.4 } else { 0.0 };
            }
            "walk" => at = at.map(|axis| axis + jitter(&mut random, 2.0)),
            "zigzag" => {
                let side = if row % 2 == 0 { 3.0 } else { -3.0 };
                at = [
                    row as f64 * 0.002,
                    side + jitter(&mut random, 1.0),
                    50.0 + side,
                ];
            }
            "straight" => {
                at = [row as f64 * 0.7, row as f64 * 0.2, 80.0]
                    .map(|axis| axis + jitter(&mut random, 0.01));
            }
            "extreme" => at = [0; 3].map(|_| jitter(&mut random, 2e9)),
            _ => {
                let radius = 1.0 + jitter(&mut random, 0.05);
                at = [
                    120.0 * radius * angle.cos(),
                    70.0 * radius * angle.sin(),
                    65.0 + 8.0 * (2.0 * angle).sin(),
                ];
            }
        }
        time = match shape.as_str() {
            "irregular" => time + (-100.0 * (1.0 - random.share()).ln()) as i64 + 1,
            "sparse" => row as i64 * 1000,
            "gaps" => time + if row % 50 < 10 { 2000 } else { 100 },
            "duplicates" => (row / 3) as i64 * 100,
            "extreme" => i64::MIN.saturating_add_unsigned(row * (u64::MAX / rows)),
            _ => row as i64 * 100,
        };
        let speed = 7.0 + angle.sin();
        writeln!(
            out,
            "{time},{:.4},{:.4},{:.4},{speed:.4}",
            at[0], at[1], at[2]
        )?;
    }
    out.flush()?;
    Ok(())
}

struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    fn share(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1_u64 << 53) as f64
    }
}
