mod beach;

use std::f32::consts::TAU;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub glyph: char,
    pub rgb: [u8; 3],
    pub glow: u8,
}

impl Cell {
    pub const EMPTY: Self = Self {
        glyph: ' ',
        rgb: [0; 3],
        glow: 0,
    };
}

// A fixed lattice keeps the grains stationary and the moving foam repeatable.
fn sample(x: i32, y: i32) -> f32 {
    let mut n = (x as u32).wrapping_mul(0x9e3779b1) ^ (y as u32).wrapping_mul(0x85ebca77);
    n = (n ^ (n >> 16)).wrapping_mul(0x7feb352d);
    n = (n ^ (n >> 15)).wrapping_mul(0x846ca68b);
    (n ^ (n >> 16)) as f32 / u32::MAX as f32
}

fn noise(x: f32, y: f32) -> f32 {
    // Noise coordinates are small and finite. Correct truncation for negatives.
    let floor = |v: f32| {
        let n = v as i32;
        n - i32::from(v < n as f32)
    };
    let (i, j) = (floor(x), floor(y));
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let u = smooth(x - i as f32);
    let v = smooth(y - j as f32);
    let row = |k| sample(i, k) * (1.0 - u) + sample(i + 1, k) * u;
    2.0 * (row(j) * (1.0 - v) + row(j + 1) * v) - 1.0
}

// Unicode Braille numbers dots down each column, with the bottom pair last.
const DOTS: [u8; 8] = [1, 8, 2, 16, 4, 32, 64, 128];

fn dots(mask: u8) -> char {
    char::from_u32(0x2800 + u32::from(mask)).unwrap()
}

#[derive(Default)]
pub struct Surf {
    sand: Vec<beach::Sand>,
    cols: usize,
    history: [(f32, f32, f32); 6],
    offsets: [(f32, f32, f32, f32); 8],
    phase: f32,
    u: f32,
    v: f32,
    fine: (f32, f32),
    dx: f32,
    dy: f32,
}

impl Surf {
    pub fn resize(&mut self, cols: u16, rows: u16, text: bool) {
        self.cols = usize::from(cols);
        self.dx = 1.0 / f32::from(cols);
        self.dy = 1.0 / f32::from(rows);
        self.offsets = std::array::from_fn(|i| {
            let dx = ((i % 2) as f32 - 0.5) * 0.5 * self.dx;
            let dy = ((i / 2) as f32 - 1.5) * 0.25 * self.dy;
            (135.0 * dx, 96.0 * dy, 120.0 * dy, 72.0 * dx)
        });
        self.sand.clear();
        self.sand.reserve(self.cols * usize::from(rows));
        for row in 0..rows {
            for col in 0..cols {
                self.sand.push(self.sand_at(col, row, text));
            }
        }
    }

    pub fn update(&mut self, seconds: f32) {
        let phase = TAU * (seconds % 14.0) / 14.0;
        self.phase = phase;
        self.u = 4.0 * phase.cos();
        self.v = 5.0 * phase.sin();
        self.fine = (4.0 * phase).sin_cos();
        self.history = std::array::from_fn(|i| {
            let p = phase - (i + 1) as f32 * TAU / 28.0;
            (p, 4.0 * p.cos(), 5.0 * p.sin())
        });
    }

    fn coordinates(&self, col: u16, row: u16) -> (f32, f32) {
        let x = (f32::from(col) + 0.5) * self.dx - 0.5;
        let y = (f32::from(row) + 0.5) * self.dy - 0.5;
        (135.0 * x + 96.0 * y, 120.0 * y - 72.0 * x)
    }

    pub fn glyph(&self, col: u16, row: u16) -> (u8, [u8; 3]) {
        let (across, along) = self.coordinates(col, row);
        let chop = noise(along * 0.56 + self.fine.0, across * 0.27 + self.fine.1);
        let d = self.depth(across, along) + 2.1 * chop;
        if d < 0.0 {
            let sand = self.beach(col, row, across, along, d, false);
            return (sand.glyph as u8, sand.rgb);
        }

        let grain = sample(col.into(), row.into());
        let variation = sample(i32::from(col) + 81282, row.into());
        let turbulent = self.water(across, along, d);
        let breaker = 0.5 + 0.5 * (self.phase * 2.0 + along * 0.037).cos();
        let reach = 15.0 + 15.0 * breaker + 6.0 * (along * 0.14 - self.phase).sin();
        let wash = (1.0 - d / reach).clamp(0.0, 1.0);
        let rim = (1.0 - d / (2.0 + 4.0 * breaker)).max(0.0);
        // Small holes advect through the advancing sheet of foam. Keep the
        // leading rim bright even when the body of the wave breaks apart.
        let bubbles = noise(0.36 * across + self.u, 0.4 * along + self.v + chop);
        let fleck = (0.25 * (grain - 0.5) + 0.17 * (variation - 0.5)) * (0.55 + wash);
        let foam = turbulent * (0.84 + 0.11 * wash + 0.36 * bubbles + 0.16 * chop);
        let s = (foam.max(0.96 * rim) + fleck).clamp(0.0, 1.0);
        let white = ((s - 0.64) * 2.95).clamp(0.0, 1.0);
        let tint = (s * s * 3.8).min(1.0);
        let rgb = [
            (tint * (16.0 + 70.0 * s) + 162.0 * white) as u8,
            (tint * (70.0 + 220.0 * s)) as u8,
            (tint * (110.0 + 137.0 * s)) as u8,
        ];
        (b" .:~+oxO08@"[(s * 10.99) as usize], rgb)
    }

    pub fn cell(&self, col: u16, row: u16) -> Cell {
        let (across, along) = self.coordinates(col, row);
        let depth = self.depth(across, along);
        if depth < 0.0 {
            return self.beach(col, row, across, along, depth, true);
        }

        // Sample the actual wave field at each dot, not just one glyph per cell.
        let mut mask = 0;
        let mut peak = 0.0_f32;
        let mut sum = 0.0;
        for (i, dot) in DOTS.into_iter().enumerate() {
            let (ax, ay, by, bx) = self.offsets[i];
            let a = across + ax + ay;
            let b = along + by - bx;
            let d = self.depth(a, b);
            if d < 0.0 {
                continue;
            }
            let light = self.water(a, b, d);
            let threshold = sample(i32::from(col), i32::from(row) * 8 + i as i32);
            if light > 0.055 + 0.65 * threshold {
                mask |= dot;
            }
            sum += light;
            peak = peak.max(light);
        }
        let mean = sum / 8.0;
        let glow = (255.0 * mean * mean) as u8;
        if mask == 0 {
            return Cell {
                glow,
                ..Cell::EMPTY
            };
        }
        let s = ((0.6 * mean + 0.4 * peak) * 32.0).round() / 32.0;
        let glyph = if mask == 255 {
            const FOAM: &[u8] = b"oxO08@";
            FOAM[((s - 0.5) * 10.0) as usize] as char
        } else {
            dots(mask)
        };
        let white = ((s - 0.58) * 2.6).clamp(0.0, 1.0);
        let tint = (2.3 * s).min(1.0);
        Cell {
            glyph,
            rgb: [
                (tint * (21.0 + 60.0 * s) + 174.0 * white) as u8,
                (tint * (55.0 + 240.0 * s)) as u8,
                (tint * (97.0 + 186.0 * s)) as u8,
            ],
            glow,
        }
    }

    fn depth(&self, across: f32, along: f32) -> f32 {
        Self::edge(along, self.phase, self.u, self.v) - across
    }

    fn edge(along: f32, p: f32, u: f32, v: f32) -> f32 {
        let tide = 2.0 * p + 0.025 * along + 0.52 * (0.066 * along - p).sin();
        16.0 * tide.sin()
            + 5.0 * (0.105 * along + p).sin()
            + 2.5 * (0.26 * along - 3.0 * p).sin()
            + 4.0 * noise(along * 0.21 + u * 0.25, v)
    }

    fn water(&self, x: f32, y: f32, depth: f32) -> f32 {
        let p = self.phase;
        let curl = noise(x * 0.093 + self.u, y * 0.103 + self.v);
        let eddy = noise(0.21 * depth + self.u + curl, 0.19 * y + self.v + curl);
        let fine = noise(x * 0.53 + self.fine.1, y * 0.58 + self.fine.0);
        let ripple = (0.28 * x - 6.0 * p + 2.0 * curl + (0.13 * y - p).sin()).sin();
        let lace = 0.43 * curl + 0.39 * eddy + 0.22 * fine + 0.14 * ripple;
        let swell = (1.0 - depth / 130.0) * (0.32 + lace * 0.61 + 0.17 * ripple);
        // Width never exceeds 27; beyond twice the width the crest weight is zero.
        if depth >= 54.0 {
            return swell.clamp(0.0, 1.0);
        }
        let width = 18.0 + 5.0 * (2.0 * p + y * 0.05).sin() + 4.0 * (y * 0.14 - p).cos();
        if depth >= 2.0 * width {
            return swell.clamp(0.0, 1.0);
        }
        let lip = (-depth / (2.9 + 1.9 * curl)).exp();
        let body = (1.0 - depth / (width * 2.2)).max(0.0);
        let crest = 0.68 * lip + 0.74 * body + lace * (0.55 + 0.62 * body);
        (crest * (2.0 - depth / width).clamp(0.0, 1.0))
            .max(swell)
            .clamp(0.0, 1.0)
    }
}
