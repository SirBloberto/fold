use super::{Op, Step, TIME, Tape, X, Y, execute};
use crate::Picture;
use std::fmt::Write;
use std::sync::Arc;

pub struct GpuProgram {
    tape: Arc<Tape>,
    frame: Vec<Step>,
    data: Vec<f32>,
}

const HEADER: usize = 6;
const BASE: usize = HEADER + 255;

impl Picture {
    pub fn gpu_program(&self) -> Option<(GpuProgram, String)> {
        let tape = &self.tape;
        let bytes = BASE
            .checked_add(tape.slots as usize)?
            .checked_mul(size_of::<f32>())?;
        if bytes > self.limits.render_bytes {
            return None;
        }
        let mut varying = vec![false; tape.slots as usize];
        varying[X] = true;
        varying[Y] = true;
        let mut frame = Vec::new();
        let mut shader = String::from(include_str!("gpu.wgsl"));
        shader.push_str("\nfn paint(pos: vec2f) -> vec4f {\n");
        writeln!(shader, "let s{X} = pos.x; let s{Y} = pos.y;").unwrap();
        let read = |slot: u32, varying: &[bool]| {
            if varying[slot as usize] {
                format!("s{slot}")
            } else {
                format!("data[{}]", BASE + slot as usize)
            }
        };
        for &step in &tape.steps {
            if step.op == Op::Hint {
                continue;
            }
            if !step.args.iter().any(|&arg| varying[arg as usize]) {
                frame.push(step);
                continue;
            }
            let [a, b, c] = step.args.map(|arg| read(arg, &varying));
            let expression = match step.op {
                Op::Add => format!("{a} + {b}"),
                Op::Sub => format!("{a} - {b}"),
                Op::Mul => format!("{a} * {b}"),
                Op::Div => format!("{a} / {b}"),
                Op::Neg => format!("-{a}"),
                Op::Sqrt => format!("sqrt({a})"),
                Op::Abs => format!("abs({a})"),
                Op::Floor => format!("floor({a})"),
                Op::Sin => format!("wave({a}, 0.0)"),
                Op::Cos => format!("wave({a}, 1.0)"),
                Op::Exp => format!("exponential({a})"),
                Op::Pow => format!("power({a}, {b})"),
                Op::Atan2 => format!("angle({a}, {b})"),
                Op::Min => format!("select({a}, {b}, {b} < {a} || nan({a}))"),
                Op::Max => format!("select({a}, {b}, {b} > {a} || nan({a}))"),
                Op::Clamp => format!("bound({a}, {b}, {c})"),
                Op::ToLinear => format!("linearize({a})"),
                Op::ToSrgb => format!("encode({a})"),
                Op::Hash => format!("hash({a}, {b})"),
                Op::IsNan => format!("select(0.0, 1.0, nan({a}))"),
                Op::AtMost => format!("select(0.0, 1.0, {a} <= {b})"),
                Op::Select => format!("select({c}, {b}, {a} != 0.0)"),
                Op::Hint => unreachable!(),
            };
            varying[step.out as usize] = true;
            writeln!(shader, "let s{} = {expression};", step.out).unwrap();
            if shader.len() > 256 * 1024 {
                return None;
            }
        }
        let [r, g, b, a] = tape.outputs.map(|arg| read(arg, &varying));
        writeln!(shader, "return vec4f({r}, {g}, {b}, {a});\n}}").unwrap();
        let mut data = vec![0.0; BASE + tape.slots as usize];
        data[HEADER..BASE].copy_from_slice(&crate::render::thresholds()[..255]);
        for &(slot, value) in &tape.constants {
            data[BASE + slot as usize] = value;
        }
        Some((
            GpuProgram {
                tape: tape.clone(),
                frame,
                data,
            },
            shader,
        ))
    }
}

impl GpuProgram {
    pub fn byte_len(&self) -> usize {
        size_of_val(self.data.as_slice())
    }

    pub fn parameters(
        &mut self,
        picture: &mut Picture,
        time: f32,
        display: bool,
    ) -> Option<&[f32]> {
        if !Arc::ptr_eq(&self.tape, &picture.tape) {
            return None;
        }
        picture.ease(time);
        self.update(picture, time, u8::from(display) as f32);
        Some(&self.data)
    }

    pub fn probe(&mut self, picture: &Picture) -> Option<(&[f32], [u32; 64])> {
        if !Arc::ptr_eq(&self.tape, &picture.tape) {
            return None;
        }
        self.update(picture, 0.375, 2.0);
        let mut slots = self.data[BASE..].to_vec();
        let canvas = picture.canvas;
        let pixels = std::array::from_fn(|i| {
            let sample = |n: usize, size: usize| ((n as f32 + 0.5) * size as f32 / 8.0) as usize;
            slots[X] = canvas.x(sample(i % 8, canvas.width));
            slots[Y] = canvas.y(sample(i / 8, canvas.height));
            execute(&self.tape.steps, &mut slots);
            let [r, g, b, a] = self.tape.outputs.map(|out| slots[out as usize]);
            crate::render::to_u32(r, g, b, a)
        });
        Some((&self.data, pixels))
    }

    fn update(&mut self, picture: &Picture, time: f32, mode: f32) {
        let canvas = picture.canvas;
        self.data[..HEADER].copy_from_slice(&[
            canvas.width as f32,
            canvas.height as f32,
            canvas.px,
            canvas.middle[0],
            canvas.middle[1],
            mode,
        ]);
        let slots = &mut self.data[BASE..];
        slots[..picture.values.len()].copy_from_slice(&picture.values);
        slots[TIME] = time;
        execute(&self.frame, slots);
    }
}
