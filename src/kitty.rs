use std::env;
use std::io::{self, BufWriter, Write};
use std::process;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use crossterm::cursor::MoveTo;
use crossterm::queue;
use crossterm::terminal::{self, BeginSynchronizedUpdate, EndSynchronizedUpdate};

use crate::pixels::Pixels;

pub fn detected() -> bool {
    let term = env::var("TERM").unwrap_or_default();
    env::var_os("TMUX").is_none()
        && !term.starts_with("screen")
        && (term == "xterm-kitty" || env::var_os("KITTY_WINDOW_ID").is_some())
}

pub struct Kitty {
    pixels: Pixels,
    output: BufWriter<io::Stdout>,
}

impl Kitty {
    pub fn new() -> Self {
        Self {
            pixels: Pixels::default(),
            output: BufWriter::with_capacity(64 * 1024, io::stdout()),
        }
    }

    pub fn draw(&mut self, size: (u16, u16), elapsed: Duration, repaint: bool) -> io::Result<()> {
        let (cols, rows) = size;
        if cols == 0 || rows == 0 {
            return Ok(());
        }
        if repaint {
            let (w, h) = match terminal::window_size() {
                Ok(s) if s.width > 0 && s.height > 0 => (s.width.into(), s.height.into()),
                _ => (usize::from(cols) * 9, usize::from(rows) * 18),
            };
            self.pixels.resize(w, h);
        }
        self.pixels.render(elapsed.as_secs_f32());
        let out = &mut self.output;
        queue!(out, BeginSynchronizedUpdate, MoveTo(0, 0))?;
        // Reuse a single image ID and placement. C=1 keeps the cursor stationary.
        write!(
            out,
            "\x1b_Ga=T,f=24,i={},s={},v={},c={cols},r={rows},C=1,",
            process::id(),
            self.pixels.width,
            self.pixels.height
        )?;
        // Kitty caps each payload at 4096 base64 characters (3072 RGB bytes).
        let mut encoded = [0; 4096];
        let mut chunks = self.pixels.rgb.chunks(3072);
        while let Some(chunk) = chunks.next() {
            let n = STANDARD.encode_slice(chunk, &mut encoded).unwrap();
            out.write_all(if chunks.len() == 0 {
                b"q=2,m=0;"
            } else {
                b"q=2,m=1;"
            })?;
            out.write_all(&encoded[..n])?;
            out.write_all(b"\x1b\\")?;
            if chunks.len() != 0 {
                out.write_all(b"\x1b_G")?;
            }
        }
        queue!(out, EndSynchronizedUpdate)?;
        out.flush()
    }
}

impl Drop for Kitty {
    fn drop(&mut self) {
        let _ = write!(self.output, "\x1b_Ga=d,d=I,i={},q=2;\x1b\\", process::id());
        let _ = self.output.flush();
    }
}
