use crate::surf::Surf;

// Four bits per scanline, plus one pixel of spacing on the right and bottom.
const W: usize = 5;
const H: usize = 6;

fn bitmap(ch: u8) -> [u8; 5] {
    match ch {
        b'.' => [0, 0, 0, 4, 0],
        b',' => [0, 0, 0, 4, 8],
        b':' => [0, 4, 0, 4, 0],
        b'~' => [0, 0, 5, 10, 0],
        b'+' => [0, 4, 14, 4, 0],
        b'*' => [0, 10, 4, 10, 0],
        b'o' => [0, 4, 10, 4, 0],
        b'x' => [0, 9, 6, 9, 0],
        b'O' => [6, 9, 9, 9, 6],
        b'0' => [6, 9, 11, 9, 6],
        b'8' => [6, 9, 6, 9, 6],
        b'@' => [6, 9, 11, 8, 7],
        _ => [0; 5],
    }
}

#[derive(Default)]
pub struct Pixels {
    surf: Surf,
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
    blur: Vec<u8>,
    scratch: Vec<u8>,
}

impl Pixels {
    pub fn resize(&mut self, width: usize, height: usize) {
        // Bound the amount of pixel data sent through the PTY on large displays.
        let scale = (1_200_000.0 / (width * height) as f32).sqrt().min(1.0);
        self.width = ((width as f32 * scale) as usize / W).max(1) * W;
        self.height = ((height as f32 * scale) as usize / H).max(1) * H;
        let len = self.width * self.height * 3;
        self.rgb.resize(len, 0);
        self.blur.resize(len, 0);
        self.scratch.resize(len, 0);
        self.surf
            .resize((self.width / W) as u16, (self.height / H) as u16, false);
    }

    pub fn render(&mut self, seconds: f32) {
        let cols = (self.width / W) as u16;
        let rows = (self.height / H) as u16;
        self.surf.update(seconds);
        let stride = self.width * 3;
        self.rgb.fill(0);
        for (y, band) in (0..rows).zip(self.rgb.chunks_exact_mut(stride * H)) {
            for x in 0..cols {
                let (ch, color) = self.surf.glyph(x, y);
                if ch == b' ' || color == [0; 3] {
                    continue;
                }
                let start = usize::from(x) * W * 3;
                for (row, bits) in band.chunks_exact_mut(stride).zip(bitmap(ch)) {
                    for i in 0..4 {
                        if bits & (8 >> i) != 0 {
                            let offset = start + 3 * i;
                            row[offset..offset + 3].copy_from_slice(&color);
                        }
                    }
                }
            }
        }

        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") {
            // SAFETY: the CPU and OS support AVX2, checked above.
            return unsafe { self.glow_avx2(stride) };
        }
        self.glow(stride);
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn glow_avx2(&mut self, stride: usize) {
        self.glow(stride);
    }

    #[inline(always)]
    fn glow(&mut self, stride: usize) {
        // Tight glow around strokes, then a wider halo across neighboring glyphs.
        horizontal(&self.rgb, &mut self.scratch, stride, 3);
        gaussian(&self.scratch, &mut self.blur, stride);
        for (ink, &glow) in self.rgb.iter_mut().zip(&self.blur) {
            *ink = (*ink - *ink / 4).saturating_add(glow - glow / 4);
        }
        horizontal(&self.blur, &mut self.scratch, stride, 9);
        gaussian(&self.scratch, &mut self.blur, stride * 3);
        for (ink, &glow) in self.rgb.iter_mut().zip(&self.blur) {
            *ink = ink.saturating_add(glow / 2);
        }
    }
}

#[inline(always)]
fn horizontal(src: &[u8], dst: &mut [u8], stride: usize, step: usize) {
    for (input, output) in src.chunks_exact(stride).zip(dst.chunks_exact_mut(stride)) {
        gaussian(input, output, step);
    }
}

// Separable binomial approximation to a Gaussian, with black outside the frame.
#[inline(always)]
fn gaussian(src: &[u8], dst: &mut [u8], step: usize) {
    let border = 2 * step;
    let end = src.len().saturating_sub(border);
    if end <= border {
        dst.copy_from_slice(src);
        return;
    }
    for (i, value) in dst[border..end].iter_mut().enumerate() {
        let a = u16::from(src[i]) + u16::from(src[i + 4 * step]);
        let b = u16::from(src[i + step]) + u16::from(src[i + 3 * step]);
        *value = ((a + 4 * b + 6 * u16::from(src[i + border])) / 16) as u8;
    }
    for i in (0..border).chain(end..src.len()) {
        let mut sum = 6 * u16::from(src[i]);
        for (distance, weight) in [(step, 4), (border, 1)] {
            if i >= distance {
                sum += weight * u16::from(src[i - distance]);
            }
            if i + distance < src.len() {
                sum += weight * u16::from(src[i + distance]);
            }
        }
        dst[i] = (sum / 16) as u8;
    }
}
