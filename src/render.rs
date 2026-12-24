mod output;
mod pool;

use std::cell::RefCell;
use std::ops::Range as Rows;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::Cancellation;
use crate::tape::{INPUTS, Kernel, LANES, Lanes, Range, Scratch, TIME, Tape, X, Y};
pub(crate) use output::thresholds;
use output::to_byte;
pub use output::to_u32;
use pool::Pool;

const TILE_ROWS: usize = 16;
const WINDOW: f32 = 0.25;
const MISSES: u8 = 3;
const REPLAN: usize = 1000;
const STAGGER: usize = 16;

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::default();
}

pub struct Renderer {
    canvas: Canvas,
    tape: Arc<Tape>,
    inputs: Arc<Vec<Range>>,
    tiles: Arc<Vec<Mutex<Tile>>>,
    pixels: Vec<u32>,
    values: Vec<f32>,
    live: bool,
    stale: bool,
    changed: Vec<Area>,
    first: bool,
    last: f32,
    pace: f32,
    pool: Pool,
}

#[derive(Clone, Copy)]
struct Plan<'a> {
    canvas: Canvas,
    tape: &'a Tape,
    inputs: &'a [Range],
    frames: usize,
}

struct Tile {
    area: Area,
    kernel: Option<Kernel>,
    steady: Option<Kernel>,
    window: Option<Window>,
    pixels: Vec<u32>,
    drawn: bool,
    fresh: bool,
}

#[derive(Clone, Copy)]
struct Window {
    phase: f32,
    lo: f32,
    hi: f32,
    work: usize,
    misses: u8,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Canvas {
    pub width: usize,
    pub height: usize,
    pub px: f32,
    pub middle: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
}

pub fn estimated_bytes(canvas: Canvas, tape: &Tape) -> Option<usize> {
    let pixels = canvas.width.checked_mul(canvas.height)?;
    let tiles = canvas
        .width
        .div_ceil(LANES)
        .checked_mul(canvas.height.div_ceil(TILE_ROWS))?;
    let instructions = tape
        .steps
        .len()
        .checked_mul(size_of::<crate::tape::Step>())?;
    let per_tile = instructions.checked_add(size_of::<Tile>() + size_of::<Area>())?;
    let buffers = pixels.checked_mul(4 * size_of::<u32>())?;
    let bytes = buffers.checked_add(tiles.checked_mul(per_tile)?)?;
    (bytes <= isize::MAX as usize).then_some(bytes)
}

impl Renderer {
    #[cfg(test)]
    pub fn new(
        tape: Arc<Tape>,
        canvas: Canvas,
        values: &[f32],
        live: bool,
        rows: Rows<usize>,
    ) -> Renderer {
        Self::build(tape, canvas, values, live, rows, None).unwrap()
    }

    pub fn build(
        tape: Arc<Tape>,
        canvas: Canvas,
        values: &[f32],
        live: bool,
        rows: Rows<usize>,
        cancel: Option<Cancellation>,
    ) -> Option<Renderer> {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let pool = Pool::new(cores);
        let areas: Vec<Area> = areas(canvas)
            .into_iter()
            .filter(|area| area.top < rows.end && rows.start < area.top + area.height)
            .collect();
        let built: Arc<Vec<Mutex<Option<Tile>>>> =
            Arc::new(areas.iter().map(|_| Mutex::new(None)).collect());
        let mut inputs = tape.inputs.clone();
        if !live {
            for (range, &value) in inputs.iter_mut().zip(values).skip(INPUTS) {
                *range = Range::of(value);
            }
        }
        let inputs = Arc::new(inputs);
        let next = AtomicUsize::new(0);
        pool.run({
            let (built, tape, inputs) = (built.clone(), tape.clone(), inputs.clone());
            let cancel = cancel.clone();
            move || loop {
                if cancel.as_ref().is_some_and(Cancellation::cancelled) {
                    break;
                }
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(&area) = areas.get(index) else {
                    break;
                };
                let phase = (index % STAGGER) as f32 / STAGGER as f32 * WINDOW;
                *lock(&built[index]) = Some(Tile::new(&tape, &inputs, area, canvas, phase));
            }
        });
        if cancel.as_ref().is_some_and(Cancellation::cancelled) {
            return None;
        }
        let tiles = Arc::into_inner(built)
            .expect("the pool has finished with the tiles")
            .into_iter()
            .map(|tile| {
                Mutex::new(
                    tile.into_inner()
                        .expect("no thread panics while building")
                        .expect("every tile is built"),
                )
            })
            .collect();
        let mut renderer = Renderer {
            canvas,
            tape,
            inputs,
            tiles: Arc::new(tiles),
            pixels: vec![0; canvas.width * canvas.height],
            values: values.to_vec(),
            live,
            stale: false,
            changed: Vec::new(),
            first: true,
            last: f32::NAN,
            pace: f32::NAN,
            pool,
        };
        renderer.show_fresh();
        Some(renderer)
    }

    pub fn set(&mut self, slot: usize, value: f32) {
        assert!(self.live, "only a live renderer takes new input values");
        if self.values[slot].to_bits() != value.to_bits() {
            self.values[slot] = value;
            self.stale = true;
        }
    }

    pub fn changed(&self) -> &[Area] {
        &self.changed
    }

    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    #[cfg(test)]
    pub fn frame(&mut self, time: f32) -> &[u32] {
        self.draw(time, None);
        &self.pixels
    }

    pub fn draw(&mut self, time: f32, cancel: Option<Cancellation>) -> bool {
        self.values[TIME] = time;
        self.time(time);
        self.changed.clear();
        let stale = std::mem::take(&mut self.stale);
        let due: Vec<usize> = (0..self.tiles.len())
            .filter(|&tile| lock(&self.tiles[tile]).due(stale, time))
            .collect();
        if !due.is_empty() {
            let canvas = self.canvas;
            let (tiles, tape, inputs) =
                (self.tiles.clone(), self.tape.clone(), self.inputs.clone());
            let values = Arc::new(self.values.clone());
            let frames = self.frames();
            let next = AtomicUsize::new(0);
            let stop = cancel.clone();
            self.pool.run(move || {
                SCRATCH.with_borrow_mut(|scratch| {
                    while let Some(&tile) = due.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if stop.as_ref().is_some_and(Cancellation::cancelled) {
                            break;
                        }
                        let plan = Plan {
                            canvas,
                            tape: &tape,
                            inputs: &inputs,
                            frames,
                        };
                        lock(&tiles[tile]).draw(scratch, &values, plan);
                    }
                })
            });
            if cancel.as_ref().is_some_and(Cancellation::cancelled) {
                return false;
            }
            self.show_fresh();
        }
        if std::mem::take(&mut self.first) {
            self.changed = self.tiles.iter().map(|tile| lock(tile).area).collect();
        }
        true
    }

    fn time(&mut self, time: f32) {
        let gap = (time - self.last).min(WINDOW);
        if gap > 0.0 {
            self.pace = if self.pace.is_nan() {
                gap
            } else {
                self.pace * 0.9 + gap * 0.1
            };
        }
        self.last = time;
    }

    fn frames(&self) -> usize {
        if self.pace > 0.0 {
            (WINDOW / self.pace).round().max(1.0) as usize
        } else {
            1
        }
    }

    fn show_fresh(&mut self) {
        for tile in self.tiles.iter() {
            let mut tile = lock(tile);
            if !tile.fresh {
                continue;
            }
            let area = tile.area;
            let mut bounds: Option<Area> = None;
            for (row, line) in tile.pixels.chunks(area.width).enumerate() {
                let start = (area.top + row) * self.canvas.width + area.left;
                let old = &mut self.pixels[start..start + area.width];
                let Some(first) = old.iter().zip(line).position(|(a, b)| a != b) else {
                    continue;
                };
                let last = old
                    .iter()
                    .zip(line)
                    .rposition(|(a, b)| a != b)
                    .unwrap_or(first);
                old[first..=last].copy_from_slice(&line[first..=last]);
                let (left, right) = match bounds {
                    Some(b) => (b.left.min(first), (b.left + b.width).max(last + 1)),
                    None => (first, last + 1),
                };
                let top = bounds.map_or(row, |b| b.top);
                bounds = Some(Area {
                    left,
                    top,
                    width: right - left,
                    height: row + 1 - top,
                });
            }
            if let Some(bounds) = bounds {
                self.changed.push(Area {
                    left: area.left + bounds.left,
                    top: area.top + bounds.top,
                    ..bounds
                });
            }
            tile.fresh = false;
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("no thread panics while drawing")
}

impl Tile {
    fn new(tape: &Tape, inputs: &[Range], area: Area, canvas: Canvas, phase: f32) -> Tile {
        let tape = specialise(tape, inputs.to_vec(), area, canvas);
        match fill(&tape) {
            Some(colour) => Tile {
                area,
                kernel: None,
                steady: None,
                window: None,
                pixels: vec![colour; area.width * area.height],
                drawn: true,
                fresh: true,
            },
            None => {
                let kernel = Kernel::new(tape);
                let window = kernel.changes.then_some(Window {
                    phase,
                    lo: f32::NAN,
                    hi: f32::NAN,
                    work: work(&kernel, area),
                    misses: 0,
                });
                Tile {
                    area,
                    kernel: Some(kernel),
                    steady: None,
                    window,
                    pixels: vec![0; area.width * area.height],
                    drawn: false,
                    fresh: false,
                }
            }
        }
    }

    fn due(&self, stale: bool, time: f32) -> bool {
        if self.window.is_some_and(|window| !window.holds(time)) {
            return true;
        }
        self.kernel
            .as_ref()
            .is_some_and(|kernel| kernel.changes || !self.drawn || (stale && kernel.reacts))
    }

    fn replan(&mut self, time: f32, plan: Plan) -> bool {
        let Some(window) = self.window.filter(|window| !window.holds(time)) else {
            return false;
        };
        let started = !window.lo.is_nan();
        let mut window = window.around(time);
        if !started {
            self.window = Some(window);
            return false;
        }
        let mut ranges = plan.inputs.to_vec();
        ranges[TIME] = Range::between(window.lo, window.hi);
        let tape = specialise(plan.tape, ranges, self.area, plan.canvas);
        let colour = fill(&tape);
        let kernel = colour.is_none().then(|| Kernel::new(tape));
        let left = kernel.as_ref().map_or(0, |kernel| work(kernel, self.area));
        let saved = window.work.saturating_sub(left).saturating_mul(plan.frames);
        let worth = colour.is_some() || saved >= REPLAN.saturating_mul(plan.tape.steps.len());
        window.misses = if worth { 0 } else { window.misses + 1 };
        if window.misses >= MISSES {
            self.window = None;
            if let Some(steady) = self.steady.take() {
                self.kernel = Some(steady);
            }
            return false;
        }
        self.window = Some(window);
        if self.steady.is_none() {
            self.steady = self.kernel.take();
        }
        match colour {
            Some(colour) => {
                self.kernel = None;
                self.pixels.fill(colour);
                self.drawn = true;
                self.fresh = true;
                true
            }
            None => {
                self.kernel = kernel;
                false
            }
        }
    }

    fn draw(&mut self, scratch: &mut Scratch, values: &[f32], plan: Plan) {
        if self.replan(values[TIME], plan) {
            return;
        }
        let canvas = plan.canvas;
        let Tile {
            area,
            kernel: Some(kernel),
            pixels,
            drawn,
            fresh,
            ..
        } = self
        else {
            return;
        };
        let x = xs(area.left, canvas);
        let ys = (0..area.height).map(|row| (row, canvas.y(area.top + row)));
        kernel.run(scratch, values, &x, ys, |row, [r, g, b, a]| {
            let line = &mut pixels[row * area.width..][..area.width];
            for (i, pixel) in line.iter_mut().enumerate() {
                *pixel = to_u32(r[i], g[i], b[i], a[i]);
            }
        });
        *drawn = true;
        *fresh = true;
    }
}

fn areas(canvas: Canvas) -> Vec<Area> {
    let mut areas = Vec::new();
    for top in (0..canvas.height).step_by(TILE_ROWS) {
        for left in (0..canvas.width).step_by(LANES) {
            areas.push(Area {
                left,
                top,
                width: LANES.min(canvas.width - left),
                height: TILE_ROWS.min(canvas.height - top),
            });
        }
    }
    areas
}

fn specialise(tape: &Tape, mut inputs: Vec<Range>, area: Area, canvas: Canvas) -> Tape {
    inputs[X] = Range::between(canvas.x(area.left), canvas.x(area.left + area.width - 1));
    inputs[Y] = Range::between(canvas.y(area.top), canvas.y(area.top + area.height - 1));
    tape.specialise(inputs)
}

impl Window {
    fn holds(self, time: f32) -> bool {
        self.lo <= time && time <= self.hi
    }

    fn around(self, time: f32) -> Window {
        let start = ((time - self.phase) / WINDOW).floor() * WINDOW + self.phase;
        let lo = start.min(time);
        Window {
            lo,
            hi: (lo + WINDOW).max(time),
            ..self
        }
    }
}

fn work(kernel: &Kernel, area: Area) -> usize {
    kernel.batch.pixel.len() * area.width * area.height
        + kernel.batch.columns.len() * area.width
        + kernel.row.len() * area.height
}

fn fill(tape: &Tape) -> Option<u32> {
    let [r, g, b, a] = tape.ranges;
    // Straight RGB varies with alpha even if premultiplied RGB is constant.
    let alpha = a.single()?;
    if alpha != 1.0 {
        return Some(to_u32(r.single()?, g.single()?, b.single()?, alpha));
    }
    match [r, g, b].map(constant_byte) {
        [Some(r), Some(g), Some(b)] => Some(0xff000000 | (r << 16) | (g << 8) | b),
        _ => None,
    }
}

fn constant_byte(range: Range) -> Option<u32> {
    let (lo, hi) = (to_byte(range.lo), to_byte(range.hi));
    (lo == hi && (!range.nan || lo == 0)).then_some(lo)
}

impl Canvas {
    pub fn pan_limit(&self, width: f32, height: f32) -> [f32; 2] {
        let room = |units: f32, pixels: usize| (units - pixels as f32 * self.px).max(0.0) / 2.0;
        [room(width, self.width), room(height, self.height)]
    }

    pub fn x(&self, col: usize) -> f32 {
        (col as f32 + 0.5 - self.width as f32 / 2.0) * self.px + self.middle[0]
    }

    pub fn y(&self, row: usize) -> f32 {
        (row as f32 + 0.5 - self.height as f32 / 2.0) * self.px + self.middle[1]
    }
}

fn xs(left: usize, canvas: Canvas) -> Lanes {
    std::array::from_fn(|i| canvas.x(left + i))
}

#[cfg(test)]
pub fn trace(
    tape: &Tape,
    canvas: Canvas,
    values: &[f32],
    wanted: impl Fn(usize) -> bool,
    mut visit: impl FnMut(usize, usize, [f32; 4]),
) {
    let mut scratch = Scratch::default();
    for area in areas(canvas) {
        let kernel = Kernel::new(specialise(tape, tape.inputs.clone(), area, canvas));
        let rows = (0..area.height).filter(|&row| wanted(area.top + row));
        let ys = rows.map(|row| (row, canvas.y(area.top + row)));
        kernel.run(
            &mut scratch,
            values,
            &xs(area.left, canvas),
            ys,
            |row, out| {
                for i in 0..area.width {
                    visit(area.left + i, area.top + row, out.map(|lanes| lanes[i]));
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::compile;
    use crate::syntax::{header::parse_header, lexer::lex, parser::parse};

    fn renderer(body: &str) -> Renderer {
        let src = format!("~fold v1 256x256\n{body}");
        let (header, rest) = parse_header(&src).unwrap();
        let program = parse(header, lex(rest, 2).unwrap()).unwrap();
        let canvas = Canvas {
            width: 256,
            height: 256,
            px: 1.0,
            middle: [0.0, 0.0],
        };
        let compiled = compile(&program, canvas).unwrap();
        let values = compiled.defaults();
        Renderer::new(Arc::new(compiled.tape), canvas, &values, true, 0..256)
    }

    fn due(renderer: &Renderer) -> usize {
        due_after_change(renderer, false)
    }

    fn due_after_change(renderer: &Renderer, stale: bool) -> usize {
        renderer
            .tiles
            .iter()
            .filter(|tile| lock(tile).due(stale, renderer.values[TIME]))
            .count()
    }

    #[test]
    fn tiles_skip_shapes_they_cannot_see() {
        let renderer = renderer("draw FRAME |> fill(#101820)\ndraw circle(20) |> fill(#ffaa00)");
        let fills = renderer
            .tiles
            .iter()
            .filter(|tile| lock(tile).kernel.is_none());
        assert_eq!(fills.count(), renderer.tiles.len() - 8);
        assert_eq!(renderer.pixels[0], 0xff101820);
    }

    #[test]
    fn still_pictures_are_drawn_once() {
        let mut renderer = renderer("draw circle(40) |> glow(#ffaa00, 30)");
        let first = renderer.frame(0.0).to_vec();
        assert_eq!(due(&renderer), 0);
        assert_eq!(renderer.frame(5.0), first);
    }

    #[test]
    fn only_changing_tiles_are_drawn_again() {
        let mut renderer = renderer(
            "draw circle(40) |> glow(#ffaa00, 30)\ndraw circle(8) |> at(sin(TIME) * 10, 0) |> fill(#ffffff)",
        );
        renderer.frame(0.0);
        let changing = due(&renderer);
        assert!(changing > 0 && changing < renderer.tiles.len() / 4);
    }

    #[test]
    fn fast_noise_leaves_tiles_it_cannot_reach() {
        let mut renderer =
            renderer("draw circle(20) |> fill(#ffffff * noise(vec2(TIME * 1000000, 0)))");
        renderer.frame(0.0);
        assert!(due(&renderer) <= 8);
    }

    #[test]
    fn layers_that_are_zero_leave_the_tile() {
        let mut renderer = renderer(
            "draw #ffffff * (0.5 + POS.x / 600)\ndraw circle(20) |> fill(#ffffff * (noise(vec2(TIME, 0)) - 0.5))",
        );
        renderer.frame(0.0);
        assert!(due(&renderer) <= 8);
    }

    #[test]
    fn spinning_shapes_leave_the_tiles_inside_their_ring() {
        let renderer = renderer(
            "draw FRAME |> fill(#101820)
draw circle(10) |> at(100, 0) |> around(8) |> spin(TIME) |> fill(#ffaa00)",
        );
        let still = |left: usize, top: usize| {
            renderer
                .tiles
                .iter()
                .map(|tile| lock(tile))
                .find(|tile| tile.area.left == left && tile.area.top == top)
                .map(|tile| tile.kernel.is_none())
        };
        for (left, top) in [(128, 128), (0, 0), (192, 0), (0, 240), (192, 240)] {
            assert_eq!(still(left, top), Some(true), "tile at ({left}, {top})");
        }
    }

    #[test]
    fn only_tiles_whose_pixels_differ_count_as_changed() {
        let mut renderer = renderer(
            "draw circle(40) |> glow(#ffaa00, 30)
draw circle(8) |> at(sin(TIME) * 10, 0) |> fill(#ffffff)",
        );
        renderer.frame(0.0);
        assert_eq!(renderer.changed().len(), renderer.tiles.len());
        renderer.frame(0.0);
        assert!(renderer.changed().is_empty());
        let before = renderer.frame(0.0).to_vec();
        let after = renderer.frame(1.0).to_vec();
        let moved = renderer.changed();
        assert!(
            !moved.is_empty() && moved.len() <= 8,
            "{} tiles changed",
            moved.len()
        );
        for (i, (a, b)) in before.iter().zip(&after).enumerate() {
            let (x, y) = (i % 256, i / 256);
            let inside = moved.iter().any(|area| {
                (area.left..area.left + area.width).contains(&x)
                    && (area.top..area.top + area.height).contains(&y)
            });
            assert!(a == b || inside, "({x}, {y}) changed outside every area");
        }
    }

    #[test]
    fn only_tiles_that_read_an_input_redraw_when_it_changes() {
        let mut renderer = renderer(
            "input glow: 0..1 = 0
draw FRAME |> fill(#101820)
draw circle(20) |> fill(#ffaa00 * glow)",
        );
        let dark = renderer.frame(0.0).to_vec();
        assert_eq!(due_after_change(&renderer, true), 8);
        renderer.set(TIME + 1, 1.0);
        let lit = renderer.frame(0.0).to_vec();
        assert_ne!(dark, lit);
        assert_eq!(dark[0], lit[0]);
        assert_eq!(due(&renderer), 0);
    }
}
