mod kitty;
mod pixels;
mod surf;

use std::io::{self, Write};
use std::time::{Duration, Instant};

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{
    self, DisableFocusChange, EnableFocusChange, Event, KeyCode, KeyEventKind, KeyModifiers,
};
use crossterm::style::{Color, ResetColor, SetBackgroundColor, SetForegroundColor};
use crossterm::terminal::{
    self, BeginSynchronizedUpdate, Clear, ClearType, DisableLineWrap, EnableLineWrap,
    EndSynchronizedUpdate, EnterAlternateScreen, LeaveAlternateScreen,
};
use crossterm::{execute, queue};
use surf::{Cell, Surf};

struct Terminal {
    focus_events: bool,
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if self.focus_events {
            let _ = execute!(io::stdout(), DisableFocusChange);
        }
        let _ = execute!(
            io::stdout(),
            EndSynchronizedUpdate,
            ResetColor,
            EnableLineWrap,
            Show,
            LeaveAlternateScreen
        );
        let _ = terminal::disable_raw_mode();
    }
}

#[derive(Default)]
struct Screen {
    surf: Surf,
    previous: Vec<Cell>,
    current: Vec<Cell>,
    scratch: Vec<u8>,
    output: Vec<u8>,
}

impl Screen {
    fn draw(&mut self, size: (u16, u16), elapsed: Duration, repaint: bool) -> io::Result<()> {
        let (cols, rows) = size;
        if cols == 0 || rows == 0 {
            return Ok(());
        }
        let out = &mut self.output;
        out.clear();
        queue!(out, BeginSynchronizedUpdate)?;
        if repaint {
            queue!(
                out,
                SetBackgroundColor(Color::Rgb { r: 0, g: 0, b: 0 }),
                Clear(ClearType::All)
            )?;
            let len = usize::from(cols) * usize::from(rows);
            self.previous.clear();
            self.previous.resize(len, Cell::EMPTY);
            self.current.resize(len, Cell::EMPTY);
            self.scratch.resize(len, 0);
            self.surf.resize(cols, rows, true);
        }

        self.surf.update(elapsed.as_secs_f32());
        let width = usize::from(cols);
        for (y, line) in (0..rows).zip(self.current.chunks_exact_mut(width)) {
            for (x, cell) in (0..cols).zip(line) {
                *cell = self.surf.cell(x, y);
            }
        }
        bloom(&mut self.current, &mut self.scratch, width);

        let mut color = None;
        let mut background = None;
        let mut previous = self.previous.iter();
        for (y, line) in (0..rows).zip(self.current.chunks_exact(width)) {
            let mut contiguous = false;
            for (x, cell) in (0..cols).zip(line) {
                if previous.next() == Some(cell) {
                    contiguous = false;
                    continue;
                }
                if !contiguous {
                    queue!(out, MoveTo(x, y))?;
                }
                if background != Some(cell.glow) {
                    let g = cell.glow;
                    let r = g.saturating_sub(48) / 2 + g / 8;
                    let b = g + g / 8;
                    queue!(out, SetBackgroundColor(Color::Rgb { r, g, b }))?;
                    background = Some(g);
                }
                if cell.glyph != ' ' && color != Some(cell.rgb) {
                    let [r, g, b] = cell.rgb;
                    queue!(out, SetForegroundColor(Color::Rgb { r, g, b }))?;
                    color = Some(cell.rgb);
                }
                out.extend_from_slice(cell.glyph.encode_utf8(&mut [0; 4]).as_bytes());
                contiguous = true;
            }
        }
        std::mem::swap(&mut self.current, &mut self.previous);
        queue!(out, EndSynchronizedUpdate)?;
        let mut stdout = io::stdout().lock();
        stdout.write_all(out)?;
        stdout.flush()
    }
}

// Spread light across neighboring cells. The wider horizontal kernel compensates
// for terminal cells being roughly twice as tall as they are wide.
fn bloom(cells: &mut [Cell], scratch: &mut [u8], width: usize) {
    let blend =
        |a: u8, b: u8, c: u8| ((u16::from(a) + 2 * u16::from(b) + u16::from(c) + 2) / 4) as u8;
    for radius in [1, 2, 3] {
        for (row, dest) in cells
            .chunks_exact(width)
            .zip(scratch.chunks_exact_mut(width))
        {
            for (x, value) in dest.iter_mut().enumerate() {
                let left = row[x.saturating_sub(radius)].glow;
                let right = row[(x + radius).min(width - 1)].glow;
                *value = blend(left, row[x].glow, right);
            }
        }
        for (i, cell) in cells.iter_mut().enumerate() {
            let above = scratch.get(i.wrapping_sub(width)).unwrap_or(&scratch[i]);
            let below = scratch.get(i + width).unwrap_or(&scratch[i]);
            cell.glow = blend(*above, scratch[i], *below);
        }
    }
    for cell in cells {
        cell.glow = (cell.glow / 4) * 3;
        for channel in &mut cell.rgb {
            *channel = channel.saturating_add(cell.glow / 2);
        }
    }
}

fn main() -> io::Result<()> {
    let mut renderer = None;
    let mut focus_events = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--kitty" | "--text" if renderer.is_none() => renderer = Some(arg == "--kitty"),
            "--pause-on-blur" => focus_events = true,
            _ => {
                eprintln!("Usage: ascii-surf [--kitty | --text] [--pause-on-blur]");
                return Ok(());
            }
        }
    }
    let use_graphics = renderer.unwrap_or_else(kitty::detected);
    terminal::enable_raw_mode()?;
    let _terminal = Terminal { focus_events };
    if focus_events {
        execute!(io::stdout(), EnableFocusChange)?;
    }
    execute!(io::stdout(), EnterAlternateScreen, Hide, DisableLineWrap)?;

    let mut screen = Screen::default();
    let mut graphics = use_graphics.then(kitty::Kitty::new);
    let mut size = terminal::size()?;
    let mut repaint = true;
    let mut manual_pause = false;
    let mut unfocused = false;
    let mut elapsed = Duration::ZERO;
    let mut last = Instant::now();
    let frame = Duration::from_secs_f64(1.0 / 30.0);
    loop {
        let now = Instant::now();
        let paused = manual_pause || unfocused;
        if !paused {
            elapsed += now - last;
        }
        last = now;
        if !paused || repaint {
            if let Some(kitty) = &mut graphics {
                kitty.draw(size, elapsed, repaint)?;
            } else {
                screen.draw(size, elapsed, repaint)?;
            }
            repaint = false;
        }
        if !paused && !event::poll(frame.saturating_sub(now.elapsed()))? {
            continue;
        }
        match event::read()? {
            Event::FocusLost if focus_events => unfocused = true,
            Event::FocusGained if focus_events => {
                unfocused = false;
                last = Instant::now();
            }
            Event::Resize(cols, rows) => {
                size = (cols, rows);
                repaint = true;
            }
            Event::Key(key) if key.kind == KeyEventKind::Press => match key.code {
                KeyCode::Esc | KeyCode::Char('q' | 'Q') => break,
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => break,
                KeyCode::Char(' ') => {
                    manual_pause = !manual_pause;
                    last = Instant::now();
                }
                _ => {}
            },
            _ => {}
        }
    }
    Ok(())
}
