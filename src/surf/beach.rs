use super::{Cell, DOTS, Surf, TAU, dots, noise, sample};

#[derive(Clone, Copy)]
enum Detail {
    Star([u8; 3]),
    Shell,
}

// Viewport-relative centers; radii are fractions of the shorter screen axis.
const DETAILS: [(f32, f32, f32, f32, Detail); 3] = [
    (0.79, 0.76, 0.061, -0.38, Detail::Star([255, 116, 84])),
    (0.61, 0.86, 0.029, 0.55, Detail::Shell),
    (0.90, 0.53, 0.024, 2.1, Detail::Shell),
];

impl Detail {
    fn ink(self, x: f32, y: f32, rotation: f32) -> Option<(char, [u8; 3])> {
        let radius = x.hypot(y);
        if radius > 1.0 {
            return None;
        }
        let angle = y.atan2(x) - rotation;
        match self {
            Self::Star(color) => {
                // Fold into five sectors and taper each gently bent arm.
                let sector = TAU / 5.0;
                let a = (angle + sector * 0.5).rem_euclid(sector) - sector * 0.5;
                let reach = radius * a.cos();
                let side = radius * a.sin() - 0.08 * reach * reach;
                let width = 0.24 * (1.0 - reach) + 0.041;
                if side.abs() > width {
                    return None;
                }
                let ridge = 1.0 - side.abs() / width;
                let glyph = if radius < 0.15 {
                    'O'
                } else if ridge > 0.68 {
                    'o'
                } else {
                    '*'
                };
                let light = 0.55 + 0.38 * ridge - 0.12 * y;
                Some((glyph, color.map(|c| (c as f32 * light) as u8)))
            }
            Self::Shell => {
                let curl = (angle / TAU - 1.65 * radius).rem_euclid(1.0);
                let rim = radius > 0.81;
                let ridge = curl.min(1.0 - curl) < 0.18;
                let (glyph, light) = if ridge || rim {
                    ('o', 0.85)
                } else {
                    ('.', 0.36)
                };
                Some((
                    glyph,
                    [248.0, 226.0, 188.0].map(|c| (c * (light - 0.16 * y)) as u8),
                ))
            }
        }
    }
}

pub(super) enum Sand {
    Detail(char, [u8; 3]),
    Grain {
        glyph: char,
        grain: f32,
        base: f32,
        texture: f32,
        fade: f32,
    },
}

impl Surf {
    fn detail(&self, col: u16, row: u16, text: bool) -> Option<(char, [u8; 3])> {
        let aspect = if text { 2.0 } else { 1.2 };
        let unit = self.dx.max(self.dy / aspect);
        for (cx, cy, radius, rotation, detail) in DETAILS {
            let r = radius / unit;
            let x = f32::from(col) + 0.5 - cx / self.dx;
            let y = (f32::from(row) + 0.5 - cy / self.dy) * aspect;
            if x.abs() > r + 0.5 || y.abs() > r + aspect * 0.5 {
                continue;
            }
            if !text {
                return detail.ink(x / r, y / r, rotation);
            }
            // Sample the silhouette at dot resolution for tall terminal cells.
            let mut mask = 0;
            let mut color = [0; 3];
            for (i, dot) in DOTS.into_iter().enumerate() {
                let u = (x + (i % 2) as f32 * 0.5 - 0.25) / r;
                let v = (y + (i / 2) as f32 * 0.5 - 0.75) / r;
                if let Some((glyph, rgb)) = detail.ink(u, v, rotation)
                    && glyph != '.'
                {
                    mask |= dot;
                    color = rgb;
                }
            }
            return (mask != 0).then(|| (dots(mask), color));
        }
        None
    }

    fn moisture(&self, across: f32, along: f32, depth: f32) -> f32 {
        let mut wet = (1.0 + depth / 4.0).max(0.0);
        // Sample the preceding three seconds of the same periodic tide. No
        // frame history is lost when pausing, resizing or crossing the loop.
        if across < 31.0 {
            for (i, &(phase, u, v)) in self.history.iter().enumerate() {
                let remaining = 1.0 - (i + 1) as f32 / 7.0;
                if wet >= remaining {
                    break;
                }
                let past = Self::edge(along, phase, u, v);
                wet = wet.max(remaining * (1.0 + (past - across) / 3.0).min(1.0));
            }
        }
        wet
    }

    pub(super) fn beach(
        &self,
        col: u16,
        row: u16,
        across: f32,
        along: f32,
        depth: f32,
        text: bool,
    ) -> Cell {
        let wet = self.moisture(across, along, depth);
        let tile = &self.sand[usize::from(row) * self.cols + usize::from(col)];
        let (glyph, grain, base, texture, fade) = match *tile {
            Sand::Detail(glyph, rgb) => {
                return Cell {
                    glyph,
                    rgb: rgb.map(|c| (f32::from(c) * (1.0 - 0.3 * wet)) as u8),
                    glow: 0,
                };
            }
            Sand::Grain {
                glyph,
                grain,
                base,
                texture,
                fade,
            } => (glyph, grain, base, texture, fade),
        };
        let glint = if grain > 0.947 {
            (self.phase * 4.0 + grain * 830.0).cos().max(0.0).powi(16)
        } else {
            0.0
        };
        let light = (base + 0.9 * glint) * texture * fade * (1.0 - 0.68 * wet);
        let light = if text {
            (light * 17.0).round() / 24.0
        } else {
            light
        };
        Cell {
            glyph: if glint > 0.55 { '+' } else { glyph },
            rgb: [255.0, 204.0 + 27.0 * glint, 150.0 + 56.0 * glint].map(|c| (c * light) as u8),
            glow: 0,
        }
    }

    pub(super) fn sand_at(&self, col: u16, row: u16, text: bool) -> Sand {
        if let Some((glyph, rgb)) = self.detail(col, row, text) {
            return Sand::Detail(glyph, rgb);
        }
        let (across, along) = self.coordinates(col, row);
        let (x, y) = (i32::from(col), i32::from(row));
        let grain = sample(x, y);
        let variation = sample(x + 81282, y);
        let patch = 0.5
            + 0.32 * noise(across * 0.063, along * 0.087)
            + 0.18 * noise(across * 0.21, along * 0.26);
        let glyph = if grain > 0.985 {
            'o'
        } else if grain > 0.947 {
            '*'
        } else if text {
            let mut mask = 0;
            for (i, dot) in DOTS.into_iter().enumerate() {
                if sample(x + 13, y * 8 + i as i32) < 0.26 + 0.34 * patch {
                    mask |= dot;
                }
            }
            if mask == 0 { '.' } else { dots(mask) }
        } else if grain > 0.96 - 0.38 * patch {
            ','
        } else {
            '.'
        };

        let fade = 1.0 - 0.48 * (across / 116.0).clamp(0.0, 1.0).powi(2);
        Sand::Grain {
            glyph,
            grain,
            base: 0.20 + 0.82 * variation.powi(2),
            texture: 0.48 + 0.85 * patch,
            fade,
        }
    }
}
