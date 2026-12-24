//! Generate well-typed scenes, then compare the public renderer to the tree walker.
use super::{Pixel, Prelude, maths, run_with};
use crate::{Value, load, render};

#[test]
fn generated_scenes() {
    check(24);
}

#[test]
#[ignore = "extended sweep, run in release mode"]
fn generated_scenes_extended() {
    check(2048);
}

fn check(count: usize) {
    let size = maths::vec2(67.0, 35.0);
    let prelude = Prelude::load(size).unwrap();
    let mut seed = 0x5eed_f01du32;
    let mut pick = |n| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % n
    };
    let transforms = [
        "at(offset, 3)",
        "spin(TIME)",
        "mirror",
        "around(5)",
        "scale(0.7)",
        "grow(-1)",
        "outline(2)",
        "repeat(19, 15)",
        "union(dot)",
        "intersect(dot)",
        "subtract(dot)",
        "pin(MID, vec2(offset, 0))",
        "smooth_union(dot, 2)",
    ];
    let looks = ["fill(#fa135980)", "glow(#0080ff, 2)", "soft(#ffaa00, 1)"];
    for case in 0..count {
        let mut source = format!(
            "~fold v1 67x35\ninput offset: -24..24 = 0\nlet dot = circle({}) |> at(6, 1)\ndraw rect({}, 9)",
            1 + pick(12),
            2 + pick(23)
        );
        for _ in 0..(2 + pick(5)) {
            source.push_str(" |> ");
            source.push_str(transforms[pick(transforms.len())]);
        }
        source.push_str(" |> ");
        source.push_str(looks[pick(looks.len())]);
        let mut picture = load(&source).expect(&source);
        picture.resize([17, 41, 67, 73][pick(4)]).unwrap();
        if pick(2) == 1 {
            picture.zoom(1.7, -5.0, 2.0).unwrap();
        }
        let canvas = picture.canvas;
        for (time, offset) in [(0.0, 0.0), (0.33, -12.0), (1.2, 9.0), (0.0, 0.0)] {
            picture.set("offset", Value::Num(offset)).unwrap();
            picture.frame(time);
            for _ in 0..8 {
                let (x, y) = (pick(canvas.width), pick(canvas.height));
                let pixel = Pixel {
                    pos: maths::vec2(canvas.x(x), canvas.y(y)),
                    time: time.into(),
                    px: canvas.px.into(),
                    size,
                };
                let (colour, _) = run_with(
                    &picture.program,
                    &prelude,
                    pixel,
                    vec![offset.into()],
                    usize::MAX,
                )
                .unwrap();
                let [r, g, b, a] = colour.channels().map(|c| c.known().unwrap());
                assert_eq!(
                    picture.pixels()[y * canvas.width + x],
                    render::to_u32(r, g, b, a),
                    "case {case}, width {}, px {}, ({x},{y}), time {time}, offset {offset}\n{source}",
                    canvas.width,
                    canvas.px
                );
            }
        }
    }
}
