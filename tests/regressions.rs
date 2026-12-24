use fold::{Cancellation, Limits, load, load_with_limits};

const SMALL: &str = "~fold v1 16x16\ndraw rgba(TIME, 0, 0, 1)";

#[test]
fn gpu_probe_matches_reference_and_rejects_replaced_tapes() {
    let mut picture =
        load("~fold v1 129x97\ndraw rgba(abs(POS.x)/64, TIME, abs(POS.y)/48, 1)").unwrap();
    let (mut program, _) = picture.gpu_program().unwrap();
    let (_, expected) = program.probe(&picture).unwrap();
    let pixels = picture.frame(0.375);
    for (i, sample) in expected.iter().enumerate() {
        let x = (2 * (i % 8) + 1) * 129 / 16;
        let y = (2 * (i / 8) + 1) * 97 / 16;
        assert_eq!(*sample, pixels[y * 129 + x]);
    }
    let size = program.byte_len();
    let params = program.parameters(&mut picture, 1.0, true).unwrap();
    assert_eq!(size_of_val(params), size);
    picture.resize(64).unwrap();
    assert!(program.parameters(&mut picture, 1.0, true).is_none());
    assert!(program.probe(&picture).is_none());
}

#[test]
fn equivalent_large_angles_draw_identically() {
    for op in ["sin", "cos"] {
        for x in ["1000000000", "TIME * 1000000000", "POS.x * 2000000000"] {
            let source = format!("~fold v1 2x2\ndraw rgba(min(abs({op}({x})), 2) - 1.5, 0, 0, 1)");
            assert_eq!(
                load(&source).unwrap().frame(1.0),
                &[0xff000000; 4],
                "{source}"
            );
        }
    }
}

#[test]
fn left_associative_chains_have_a_depth_limit() {
    for suffix in [" + 1", " |> abs", ".x"] {
        let source = format!("~fold v1 8x8\nlet v = 0{}", suffix.repeat(1024));
        assert!(load(&source).err().unwrap().contains("too deeply nested"));
    }
}

#[test]
fn refusal_preserves_the_previous_view() {
    let limits = Limits {
        render_bytes: 1024 * 1024,
        ..Limits::default()
    };
    let mut p = load_with_limits(SMALL, limits).unwrap();
    let before = p.frame(0.5).to_vec();
    assert!(p.resize(1024).is_err());
    assert!(p.resize(usize::MAX).is_err());
    assert_eq!((p.width(), p.height()), (16, 16));
    assert_eq!(p.pixels(), before);
    p.resize(32).unwrap();
    assert_eq!(p.frame(0.5).len(), 1024);
    assert!(load("~fold v1 65536x65536\ndraw #ffffff").is_err());
}

#[test]
fn repeated_calls_share_one_compile_budget() {
    let mut source = String::from("~fold v1 8x8\nfunc f0(x) { return sin(x) }\n");
    for i in 1..=9 {
        let j = i - 1;
        source += &format!("func f{i}(x) {{ return f{j}(x) + f{j}(x) }}\n");
    }
    source += "draw rgba(f9(POS.x), 0, 0, 1)";
    let limits = Limits {
        compile_work: 1000,
        ..Limits::default()
    };
    let error = load_with_limits(&source, limits).err().unwrap();
    assert!(error.contains("compilation work budget"), "{error}");
    assert!(load(&source).is_ok());
}

#[test]
fn cancelled_frames_can_be_retried() {
    let mut p = load(SMALL).unwrap();
    let cancel = Cancellation::default();
    cancel.clone().cancel();
    assert!(p.frame_cancellable(0.5, &cancel).is_none());
    assert!(p.pixels().is_empty());
    let pixels = p.frame_cancellable(0.5, &Cancellation::default()).unwrap();
    assert_eq!(pixels, load(SMALL).unwrap().frame(0.5));
    assert!(p.frame_cancellable(1.0, &cancel).is_none());
    assert_eq!(p.frame(1.0), load(SMALL).unwrap().frame(1.0));
}
