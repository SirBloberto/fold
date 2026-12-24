mod eval;
mod maths;
mod png;
mod render;
mod syntax;
mod tape;

use eval::Declared;
use maths::Rgba;
pub use render::Area;
use render::{Canvas, Renderer};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use syntax::ast::Program;
pub use tape::GpuProgram;
use tape::{Scalar, Tape};

const DEEPEST: f32 = 1000.0;
const LARGEST: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Num(f32),
    Colour([f32; 4]),
}

#[derive(Clone, Debug)]
pub struct Input {
    pub name: String,
    pub range: Option<(f32, f32)>,
    pub default: Value,
}

#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    fn cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub render_bytes: usize,
    pub compile_work: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            render_bytes: 1024 * 1024 * 1024,
            compile_work: 2_000_000,
        }
    }
}

pub struct Picture {
    limits: Limits,
    program: Program,
    canvas: Canvas,
    zoom: f32,
    inputs: Vec<Declared>,
    values: Vec<f32>,
    tape: Arc<Tape>,
    live: bool,
    easing: Vec<Ease>,
    rows: Option<Range<usize>>,
    renderer: Option<Renderer>,
}

struct Ease {
    slot: usize,
    from: Vec<f32>,
    to: Vec<f32>,
    seconds: f32,
    elapsed: f32,
    last: f32,
}

pub fn load(source: &str) -> Result<Picture, String> {
    load_with_limits(source, Limits::default())
}

pub fn load_with_limits(source: &str, limits: Limits) -> Result<Picture, String> {
    if source.len() > LARGEST {
        return Err(format!(
            "the file is {} bytes, more than the limit of 1,000,000",
            source.len()
        ));
    }
    let (header, rest) = syntax::header::parse_header(source)?;
    let tokens = syntax::lexer::lex(rest, 2)?;
    let program = syntax::parser::parse(header, tokens)?;
    let canvas = Canvas {
        width: program.header.width as usize,
        height: program.header.height as usize,
        px: 1.0,
        middle: [0.0, 0.0],
    };
    let compiled = compile(&program, canvas, limits)?;
    eval::validate(&program)?;
    Ok(Picture {
        limits,
        program,
        canvas,
        zoom: 1.0,
        values: compiled.defaults(),
        inputs: compiled.inputs,
        tape: Arc::new(compiled.tape),
        live: false,
        easing: Vec::new(),
        rows: None,
        renderer: None,
    })
}

fn compile(program: &Program, canvas: Canvas, limits: Limits) -> Result<eval::Compiled, String> {
    let compiled = eval::compile_with(program, canvas, limits.compile_work)?;
    let bytes = render::estimated_bytes(canvas, &compiled.tape)
        .ok_or("render size overflows address space")?;
    if bytes > limits.render_bytes {
        return Err(format!(
            "render needs an estimated {bytes} bytes, budget is {}",
            limits.render_bytes
        ));
    }
    Ok(compiled)
}

impl Picture {
    pub fn width(&self) -> usize {
        self.canvas.width
    }

    pub fn height(&self) -> usize {
        self.canvas.height
    }

    pub fn inputs(&self) -> Vec<Input> {
        let known = |channel: Scalar| channel.known().unwrap_or(0.0);
        let describe = |input: &Declared| Input {
            name: input.name.clone(),
            range: input.range,
            default: match input.default[..] {
                [n] => Value::Num(n),
                [r, g, b, a] => {
                    let linear = Rgba {
                        r: r.into(),
                        g: g.into(),
                        b: b.into(),
                        a: a.into(),
                    };
                    Value::Colour(linear.to_srgb().map(known))
                }
                _ => unreachable!("an input is one num or four channels"),
            },
        };
        self.inputs.iter().map(describe).collect()
    }

    pub fn set(&mut self, name: &str, value: Value) -> Result<(), String> {
        let (slot, channels) = self.target(name, value)?;
        self.easing.retain(|ease| ease.slot != slot);
        self.put(slot, &channels);
        Ok(())
    }

    pub fn set_eased(&mut self, name: &str, value: Value, seconds: f32) -> Result<(), String> {
        let (slot, to) = self.target(name, value)?;
        self.easing.retain(|ease| ease.slot != slot);
        if seconds.is_nan() || seconds <= 0.0 {
            self.put(slot, &to);
            return Ok(());
        }
        self.easing.push(Ease {
            slot,
            from: self.values[slot..slot + to.len()].to_vec(),
            to,
            seconds,
            elapsed: 0.0,
            last: f32::NAN,
        });
        Ok(())
    }

    fn target(&self, name: &str, value: Value) -> Result<(usize, Vec<f32>), String> {
        let Some(input) = self.inputs.iter().find(|input| input.name == name) else {
            return Err(format!("there is no input named `{name}`"));
        };
        let channels = match (input.range, value) {
            (Some((lo, hi)), Value::Num(n)) => vec![if n.is_nan() {
                lo
            } else {
                n.clamp(lo, hi) + 0.0
            }],
            (None, Value::Colour([r, g, b, a])) => {
                let colour = Rgba::from_srgb(r.into(), g.into(), b.into(), a.into()).valid();
                colour.channels().map(|c| c.known().unwrap_or(0.0)).to_vec()
            }
            (Some(_), Value::Colour(_)) => return Err(format!("`{name}` is a num")),
            (None, Value::Num(_)) => return Err(format!("`{name}` is a colour")),
        };
        Ok((input.slot, channels))
    }

    fn put(&mut self, first: usize, channels: &[f32]) {
        let slots = first..first + channels.len();
        if !self.live && self.values[slots.clone()] != *channels {
            self.live = true;
            self.renderer = None;
        }
        for (slot, &channel) in slots.zip(channels) {
            self.values[slot] = channel;
            if let Some(renderer) = self.renderer.as_mut().filter(|_| self.live) {
                renderer.set(slot, channel);
            }
        }
    }

    fn ease(&mut self, time: f32) {
        let mut steps = Vec::new();
        for ease in &mut self.easing {
            let gap = time - ease.last;
            if gap > 0.0 {
                ease.elapsed += gap;
            }
            ease.last = time;
            let t = (ease.elapsed / ease.seconds).min(1.0);
            let s = t * t * (3.0 - 2.0 * t);
            let channels: Vec<f32> = if t >= 1.0 {
                ease.to.clone()
            } else {
                let pairs = ease.from.iter().zip(&ease.to);
                pairs.map(|(&from, &to)| from + (to - from) * s).collect()
            };
            steps.push((ease.slot, channels));
        }
        self.easing.retain(|ease| ease.elapsed < ease.seconds);
        for (slot, channels) in steps {
            self.put(slot, &channels);
        }
    }

    pub fn resize(&mut self, width: usize) -> Result<(), String> {
        self.view(width, self.zoom, self.canvas.middle)
    }

    pub fn zoom(&mut self, scale: f32, x: f32, y: f32) -> Result<(), String> {
        self.view(self.canvas.width, scale, [x, y])
    }

    pub fn middle(&self) -> [f32; 2] {
        self.canvas.middle
    }

    fn view(&mut self, width: usize, zoom: f32, middle: [f32; 2]) -> Result<(), String> {
        let header = &self.program.header;
        let (across, down) = (header.width as f32, header.height as f32);
        let width = width.max(1);
        let height = ((down * width as f32 / across).round() as usize).max(1);
        let zoom = if zoom.is_nan() {
            1.0
        } else {
            zoom.clamp(1.0, DEEPEST)
        };
        let px = across / width as f32 / zoom;
        let inside = |at: f32, room: f32| {
            if at.is_nan() {
                0.0
            } else {
                at.clamp(-room, room) + 0.0
            }
        };
        let mut canvas = Canvas {
            width,
            height,
            px,
            middle,
        };
        let [x, y] = canvas.pan_limit(across, down);
        canvas.middle = [inside(middle[0], x), inside(middle[1], y)];
        if canvas == self.canvas {
            return Ok(());
        }
        if px != self.canvas.px || width != self.canvas.width || height != self.canvas.height {
            self.tape = Arc::new(compile(&self.program, canvas, self.limits)?.tape);
        }
        self.canvas = canvas;
        self.zoom = zoom;
        self.renderer = None;
        Ok(())
    }

    pub fn band(&mut self, rows: Range<usize>) {
        if self.rows.as_ref() != Some(&rows) {
            self.rows = Some(rows);
            self.renderer = None;
        }
    }

    /// Returns straight sRGB pixels packed as 0xAARRGGBB, with linear opacity.
    pub fn frame(&mut self, time: f32) -> &[u32] {
        self.render(time, None).expect("uncancellable frame")
    }

    pub fn frame_cancellable(&mut self, time: f32, cancel: &Cancellation) -> Option<&[u32]> {
        self.render(time, Some(cancel.clone()))
    }

    fn render(&mut self, time: f32, cancel: Option<Cancellation>) -> Option<&[u32]> {
        if cancel.as_ref().is_some_and(Cancellation::cancelled) {
            return None;
        }
        self.ease(time);
        if self.renderer.is_none() {
            let rows = self.rows.clone().unwrap_or(0..self.canvas.height);
            self.renderer = Renderer::build(
                self.tape.clone(),
                self.canvas,
                &self.values,
                self.live,
                rows,
                cancel.clone(),
            );
        }
        if !self.renderer.as_mut()?.draw(time, cancel) {
            self.renderer = None;
            return None;
        }
        Some(self.pixels())
    }

    pub fn changed(&self) -> &[Area] {
        self.renderer.as_ref().map_or(&[], Renderer::changed)
    }

    /// Last rendered frame in the same 0xAARRGGBB format as `frame`.
    pub fn pixels(&self) -> &[u32] {
        self.renderer.as_ref().map_or(&[], Renderer::pixels)
    }

    pub fn png(&mut self, time: f32) -> Vec<u8> {
        let canvas = self.canvas;
        png::encode(canvas.width, canvas.height, self.frame(time))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(body: &str) -> Picture {
        load(&format!(
            "~fold v1 64x64
{body}"
        ))
        .unwrap()
    }

    #[test]
    fn input_declarations_cannot_depend_on_resolution() {
        for body in [
            "input n: 0..1 = PX",
            "input n: 0..PX = 1",
            "let step = PX\ninput n: step..10 = 2",
            "func step(x) { return x * PX }\ninput n: 0..1 = step(1)",
            "input tint = rgba(PX, 0, 0, 1)",
            "input n: 0..1 = max(PX - 1, 0)",
        ] {
            let err = load(&format!("~fold v1 8x8\n{body}")).err().expect(body);
            assert!(err.contains("PX") && err.contains("column 1"), "{err}");
        }
        let mut p = picture("input n: 0..SIZE.x = 2\ndraw circle(n * PX) |> fill(#ffffff)");
        p.resize(32).unwrap();
        p.zoom(4.0, 0.0, 0.0).unwrap();
        assert_eq!(p.frame(0.0)[16 * 32 + 16], 0xffffffff);
    }

    #[test]
    fn unused_functions_check_names_but_keep_call_site_types() {
        for body in [
            "func unused(x) { return missing }",
            "func unused(x) { return missing(x) }",
            "func unused(x) { return y => missing + y }",
            "func unused(x) { return missing }\nlet missing = 1",
        ] {
            let err = load(&format!("~fold v1 8x8\n{body}")).err().expect(body);
            assert!(err.contains("missing") && err.contains("line 2"), "{err}");
        }
        picture("func generic(x) { return x + #ffffff }\nfunc apply(f, x) { return f(sin(x)) }");
    }

    #[test]
    fn cookbook_label_is_ten_units_below_the_icon() {
        let mut p = load("~fold v1 256x256\nlet icon = rounded_rect(64, 64, 14)\nlet label = rounded_rect(80, 12, 6) |> pin(TOP, anchor(icon, BOTTOM) + vec2(0, 10))\ndraw label |> fill(#cccccc)").unwrap();
        let pixels = p.frame(0.0);
        for y in 0..256 {
            let expected = if (170..182).contains(&y) {
                0xffcccccc
            } else {
                0
            };
            assert_eq!(pixels[y * 256 + 128], expected, "row {y}");
        }
    }

    #[test]
    fn inputs_describe_themselves() {
        let picture = picture(
            "input level: 0..10 = 4
input tint = #ff8000
draw tint * (level / 10)",
        );
        let inputs = picture.inputs();
        assert_eq!(inputs[0].name, "level");
        assert_eq!(inputs[0].range, Some((0.0, 10.0)));
        assert_eq!(inputs[0].default, Value::Num(4.0));
        assert_eq!(inputs[1].range, None);
        let Value::Colour([r, g, b, a]) = inputs[1].default else {
            panic!("tint is a colour");
        };
        assert!((r - 1.0).abs() < 1e-5 && (g - 128.0 / 255.0).abs() < 1e-5);
        assert!(b.abs() < 1e-5 && (a - 1.0).abs() < 1e-5);
    }

    #[test]
    fn nums_are_clamped_to_their_range() {
        let mut picture = picture(
            "input level: 0..1 = 0
draw #ffffff * level",
        );
        assert_eq!(picture.frame(0.0)[0], 0x000000);
        picture.set("level", Value::Num(1.0)).unwrap();
        assert_eq!(picture.frame(0.0)[0], 0xffffffff);
        picture.set("level", Value::Num(-3.0)).unwrap();
        assert_eq!(picture.frame(0.0)[0], 0x000000);
        picture.set("level", Value::Num(7.0)).unwrap();
        assert_eq!(picture.frame(0.0)[0], 0xffffffff);
        picture.set("level", Value::Num(f32::NAN)).unwrap();
        assert_eq!(picture.frame(0.0)[0], 0x000000);
    }

    #[test]
    fn opacity_alone_can_change_a_tile() {
        let mut p = picture("draw #000000 * TIME");
        assert_eq!(p.frame(0.0)[0], 0);
        assert_eq!(p.frame(0.5)[0], 0x80000000);
        assert!(!p.changed().is_empty());
        assert_eq!(p.frame(1.0)[0], 0xff000000);
        assert_eq!(p.png(1.0)[25], 2);
        assert_eq!(p.png(0.5)[25], 6);
    }

    #[test]
    fn translucent_layers_are_composited_before_unpremultiplication() {
        let mut p = picture("draw #ff0000 * 0.5\ndraw #0000ff * 0.5");
        assert_eq!(p.frame(0.0)[0], 0xbf9c00d5);
    }

    #[test]
    fn colours_arrive_as_srgb() {
        let mut picture = picture(
            "input tint = #000000
draw tint",
        );
        let orange = [1.0, 128.0 / 255.0, 0.0, 1.0];
        picture.set("tint", Value::Colour(orange)).unwrap();
        let mut literal = self::picture("draw #ff8000");
        assert_eq!(picture.frame(0.0), literal.frame(0.0));
    }

    #[test]
    fn inputs_go_live_on_the_first_change() {
        let mut picture = picture("input level: 0..1 = 0.5\ndraw #ffffff * level");
        picture.frame(0.0);
        picture.set("level", Value::Num(0.5)).unwrap();
        assert!(!picture.live);
        picture.set("level", Value::Num(0.25)).unwrap();
        assert!(picture.live);
        let mut literal = self::picture("draw #ffffff * 0.25");
        assert_eq!(picture.frame(0.0), literal.frame(0.0));
    }

    #[test]
    fn files_over_a_million_bytes_fail_to_load() {
        let header = "~fold v1 8x8\ndraw #ffffff\n";
        let fits = format!("{header}{}", "/".repeat(LARGEST - header.len()));
        assert!(load(&fits).is_ok());
        let over = format!("{fits}/");
        assert_eq!(
            load(&over).err().as_deref(),
            Some("the file is 1000001 bytes, more than the limit of 1,000,000")
        );
    }

    #[test]
    fn eased_inputs_move_along_a_smoothstep() {
        let mut picture = picture("input level: 0..1 = 0\ndraw #ffffff * level");
        picture.set_eased("level", Value::Num(1.0), 2.0).unwrap();
        let mut half = self::picture("draw #ffffff * 0.5");
        let mut quarter = self::picture("draw #ffffff * 0.15625");
        assert_eq!(picture.frame(10.0)[0], 0x000000);
        assert_eq!(picture.frame(10.5), quarter.frame(0.0));
        assert_eq!(picture.frame(11.0), half.frame(0.0));
        assert_eq!(picture.frame(13.0)[0], 0xffffffff);
        assert!(picture.easing.is_empty());
    }

    #[test]
    fn easing_survives_time_wrapping_back() {
        let mut picture = picture("input level: 0..1 = 0\ndraw #ffffff * level");
        picture.set_eased("level", Value::Num(1.0), 2.0).unwrap();
        picture.frame(65535.0);
        picture.frame(65536.0);
        let mut half = self::picture("draw #ffffff * 0.5");
        assert_eq!(picture.frame(0.0), half.frame(0.0));
        assert_eq!(picture.frame(1.0)[0], 0xffffffff);
    }

    #[test]
    fn setting_an_input_stops_its_easing() {
        let mut picture = picture("input level: 0..1 = 0\ndraw #ffffff * level");
        picture.set_eased("level", Value::Num(1.0), 2.0).unwrap();
        picture.frame(0.0);
        picture.set("level", Value::Num(0.0)).unwrap();
        assert_eq!(picture.frame(5.0)[0], 0x000000);
        picture.set_eased("level", Value::Num(1.0), 0.0).unwrap();
        assert_eq!(picture.frame(5.0)[0], 0xffffffff);
    }

    #[test]
    fn a_band_draws_the_same_rows() {
        let body = "draw circle(20) |> fill(#ffaa00 * (0.5 + 0.5 * sin(TIME)))";
        let mut whole = picture(body);
        let mut band = picture(body);
        band.band(16..40);
        let (whole, band) = (whole.frame(1.0).to_vec(), band.frame(1.0).to_vec());
        assert_eq!(whole[16 * 64..40 * 64], band[16 * 64..40 * 64]);
    }

    #[test]
    fn inputs_survive_a_resize() {
        let mut picture = picture(
            "input level: 0..1 = 0
draw #ffffff * level",
        );
        picture.set("level", Value::Num(1.0)).unwrap();
        picture.resize(16).unwrap();
        assert_eq!((picture.width(), picture.height()), (16, 16));
        assert_eq!(picture.frame(0.0)[0], 0xffffffff);
    }

    #[test]
    fn a_zoom_draws_part_of_a_larger_picture() {
        let body = "draw circle(20) |> at(6, 10) |> glow(#ffaa00, 9)
draw #3060ff * (0.5 + 0.5 * sin(POS.x * POS.y / 40))";
        let mut large = picture(body);
        large.resize(128).unwrap();
        let large = large.frame(0.0).to_vec();
        let mut zoomed = picture(body);
        zoomed.zoom(2.0, 16.0, 16.0).unwrap();
        let zoomed = zoomed.frame(0.0).to_vec();
        for row in 0..64 {
            assert_eq!(
                zoomed[row * 64..][..64],
                large[(row + 64) * 128 + 64..][..64],
                "row {row}"
            );
        }
    }

    #[test]
    fn compiled_ranges_cover_rounded_views_and_opposite_pans() {
        let mut picture = load("~fold v1 16x9\ndraw #ffffff").unwrap();
        for width in 1..=33 {
            picture.resize(width).unwrap();
            for zoom in [1.0, 1.7, 1000.0] {
                for edge in [-100.0, 100.0] {
                    picture.zoom(zoom, edge, edge).unwrap();
                    let canvas = picture.canvas;
                    let x = picture.tape.inputs[tape::X];
                    let y = picture.tape.inputs[tape::Y];
                    assert!(x.lo <= canvas.x(0) && canvas.x(canvas.width - 1) <= x.hi);
                    assert!(y.lo <= canvas.y(0) && canvas.y(canvas.height - 1) <= y.hi);
                }
            }
        }
    }

    #[test]
    fn a_zoom_stays_inside_the_picture() {
        let mut picture = picture("draw #ffffff");
        picture.zoom(4.0, 1000.0, -1000.0).unwrap();
        assert_eq!(picture.middle(), [24.0, -24.0]);
        picture.zoom(0.5, 1000.0, f32::NAN).unwrap();
        assert_eq!(picture.middle(), [0.0, 0.0]);
    }

    #[test]
    fn setting_the_wrong_input_fails() {
        let mut picture = picture(
            "input level: 0..1 = 0
input tint = #000000
draw tint * level",
        );
        assert_eq!(
            picture.set("glow", Value::Num(1.0)),
            Err("there is no input named `glow`".into())
        );
        assert_eq!(
            picture.set("level", Value::Colour([1.0; 4])),
            Err("`level` is a num".into())
        );
        assert_eq!(
            picture.set("tint", Value::Num(1.0)),
            Err("`tint` is a colour".into())
        );
    }
}
