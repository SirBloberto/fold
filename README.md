# Fold

**Live vector graphics: every pattern is space, folded.**

Fold (`.fld`) is a picture format that is also a tiny, safe program. A `.fld` file loads like an image, but it computes itself from its inputs every frame. So it can animate, react to hover or progress, and be driven by data, while staying small and readable.

```
~fold v1 256x256
input progress: 0..1 = 0

let sun = circle(80 + progress * 20)
let w = 20 + sin(TIME * 2) * 6

draw rect(30, 8) |> at(110, 0) |> around(12) |> spin(TIME * 0.2) |> fill(#ffaa00)
draw sun |> glow(#ffaa00, w)
draw sun |> fill(#ffaa00)
```

A sun with twelve spinning rays and a breathing glow, whose size follows a `progress` value set by the host app. It is sharp at any resolution.

## Why Fold

- **Layers like SVG:** a file is a list of `draw`s, painted in order.
- **Pixels like a shader:** every shape is a distance function and every look is per-pixel maths. Glows, soft shadows, patterns and noise are one call each.
- **Folding space:** repeat, mirror and rotate by folding space rather than copying shapes. Twelve rays cost the same as one.
- **Safe to load from anyone:** no I/O, no scripts, bounded work. A file can only compute pixels from the inputs it declares.
- **Deterministic:** the same file and inputs give the same pixels on every machine.

Good for animated icons and loaders, UI that reacts to hover or progress, data-driven badges, generative art, and procedural textures in kilobytes.

## Documentation

| Document | For |
|---|---|
| [docs/SPEC.md](docs/SPEC.md) | The whole language, on one page |
| [docs/COOKBOOK.md](docs/COOKBOOK.md) | Recipes for common goals |
| [src/prelude.fld](src/prelude.fld) | The standard library, written in Fold |
| [docs/ENGINE.md](docs/ENGINE.md) | Implementers: determinism, limits, host API, conformance |
| [docs/PRINCIPLES.md](docs/PRINCIPLES.md) | The design rules every change is checked against |

## Status

**Early development.** The engine runs the language in SPEC.md, reloads files live and renders on all cores. The engine compiles a file into a flat list of maths steps at load time and recompiles when the raster dimensions or pixel size change. The canvas is drawn in tiles, and each tile keeps only the steps that can affect it, so a shape costs nothing where it cannot be seen. Each step runs once per frame, row, column or pixel, depending on what it reads, and tiles that do not depend on `TIME` are drawn once. It also runs in the browser as WebAssembly, with a gallery and a live editor whose sliders drive each file's inputs. The engine tracks layout bounds through common transforms and shape combinations. Unknown or unbounded shapes use canvas anchors. The desktop viewer shows inputs at their defaults. [`examples/`](examples/) has scenes from a five-line eclipse to a black hole, neon signs, meshing gears, stained glass, a kaleidoscope, liquid metal and a living contour map.

## Running

Requires [Rust](https://rustup.rs).

```bash
cargo run --release -- examples/sun.fld
```

A window opens and redraws live as you edit and save the file. The console prints frame timing once a second. Press Escape to close.

To save a single frame as a PNG, at the header's size or at any width:

```bash
cargo run --release -- render examples/blackhole.fld blackhole.png --time 5
cargo run --release -- render examples/blackhole.fld wallpaper.png --time 5 --width 3840
```

PNG and browser output preserve transparency. The desktop viewer previews it over black. For a solid background in every host, start with a draw such as `draw #101820`. Rust callers receive straight sRGB pixels packed as `0xAARRGGBB` from `frame()` and `pixels()`.

### In the browser

[`web/`](web/) holds the WebAssembly player ([fold.js](web/fold.js)) and the gallery. Build the player, then serve the repository root with any static server and open `/web/`:

```bash
rustup target add wasm32-unknown-unknown
cargo web
python -m http.server
```

The gallery uses hardware WebGPU for active playback when available. CPU workers render stills and the first frames while the shader compiles. They take over if preparation fails, the output check fails or the device is lost. The editor shows the active renderer. Open `/web/?cpu` to force CPU rendering.

In the editor, scrolling over the picture zooms in, dragging moves the view and a double-click shows the whole picture again. Every zoom is rendered from the source, so edges stay sharp at any depth. A picture that declares `pointer_x` and `pointer_y` inputs, in canvas units, has them set from the mouse, both on its card and in the editor. A picture that declares any of `sound_level`, `sound_bass` and `sound_treble`, each from 0 to 1, gets a button in the editor that drives them from the microphone.

When embedding Fold, `picture.draw(canvas, time)` starts preparation automatically. Use `await picture.prepareGpu()` to warm up explicitly. It returns a boolean. Use `Fold.start(module, { gpu: false })` for CPU rendering. The `changes()` API, desktop viewer and PNG export use the CPU.

`cargo test` runs the unit tests and the conformance suite in [`tests/conformance`](tests/conformance).

### Engine checks

After building and serving the repository as above, open [the GPU checks](tests/gpu.html) on localhost in a browser with hardware WebGPU. The page compares all 26 examples and seven focused programs against the CPU at four times each. It also checks canvas presentation, resize, zoom, pipeline reuse, shader failure and device loss.

Run `cargo test --workspace --release -- --include-ignored` for the extended differential sweep and `cargo clippy --workspace --all-targets -- -D warnings` for lint checks.

Run `cargo bench --bench engine` to print CSV for three trials of each gallery file. Set `FOLD_WIDTH` to change the default 320-pixel width. Compare per-scene medians on the same machine. Each row measures load plus resize, one first frame, 32 playback frames, one jump to eight seconds and 47 resumed frames. Times are totals in microseconds. File I/O, PNG encoding and display are excluded.

For host budgets, recoverable view changes and cooperative cancellation, see [Engine limits](docs/ENGINE.md#4-limits).
