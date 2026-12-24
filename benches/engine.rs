use std::hint::black_box;
use std::time::Instant;
use std::{env, fs, path::Path};

fn main() {
    let width =
        env::var("FOLD_WIDTH").map_or(320, |v| v.parse::<usize>().expect("invalid FOLD_WIDTH"));
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut paths: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "fld"))
        .collect();
    paths.sort();
    println!("scene,width,height,trial,load_us,first_us,play_us,seek_us,resume_us");
    for path in paths {
        let source = fs::read_to_string(&path).unwrap();
        let name = path.file_stem().unwrap().to_str().unwrap();
        for trial in 0..3 {
            let start = Instant::now();
            let mut p = fold::load(&source).unwrap();
            p.resize(width).unwrap();
            let load = start.elapsed().as_micros();
            let mut frames = |time: f32, count: usize| {
                let start = Instant::now();
                for i in 0..count {
                    black_box(p.frame(time + i as f32 / 60.0));
                }
                start.elapsed().as_micros()
            };
            let first = frames(0.0, 1);
            let play = frames(1.0 / 60.0, 32);
            let seek = frames(8.0, 1);
            let resume = frames(8.0 + 1.0 / 60.0, 47);
            println!(
                "{name},{width},{},{trial},{load},{first},{play},{seek},{resume}",
                p.height()
            );
        }
    }
}
