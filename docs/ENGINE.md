# Fold engine requirements

For people implementing Fold. The language itself is defined in [SPEC.md](SPEC.md), and the standard library in [prelude.fld](../src/prelude.fld).

## 1. Loading
1. Read the header. Refuse unknown versions, naming both the file's version and the supported one.
2. Load the prelude, then the file. The prelude is Fold source shipped with the engine.
3. Lex, parse and check. Report source errors during loading, with a line and column for syntax, unknown names, wrong arguments, types, redefinition and recursion. Report host budget refusals at load or view changes. A successful view must render without language errors. Error messages name types as `num`, `vec2`, `rgba`, `shape` and `func`.
## 2. Rendering
- The host chooses the output width. The height follows from the header's aspect ratio, rounded to whole pixels. `PX` is the size of one output pixel in canvas units: the header's width divided by the output width.
- The host may zoom in by a factor from 1 to 1000 around a centre point. The output then shows that part of the canvas at the same output size, `PX` shrinks by the zoom factor, and the centre is moved so the view stays inside the canvas.
- Each pixel is sampled at its centre.
- Colour literals are converted from sRGB to linear light when evaluated. All colour maths and compositing happen in premultiplied linear light, and the final canvas is converted back to sRGB.
- Round alpha × 255 to the nearest integer, rounding ties up. If the byte is zero, output transparent black. Otherwise divide each premultiplied channel by the original floating-point alpha before converting to sRGB.
- Each straight RGB channel becomes an 8-bit sRGB value by counting how many of 255 thresholds it reaches. Threshold *k* is the linear-light value of sRGB (*k* − ½) / 255, rounded to the nearest 32-bit float. NaN and negative values give 0. Values of 1 or more give 255.
- A colour containing NaN is drawn as transparent.

### 2.1 Bounds
Shapes may carry a layout box for `anchor` and `pin`. This box can be larger than the visible shape.
- Built-in shapes have **exact** boxes, except paths: a path's box surrounds all of its points, including the control points of its curves, so it may be larger than the path.
- `at` and `pin` move the box. `scale` scales its corners. `spin` encloses all four rotated corners. `mirror` includes the reflection. `around` uses a square centred on the origin with half-size equal to the farthest corner's radius.
- `grow` offsets the edges and `outline` expands by half the stroke width. An axis that shrinks past zero collapses to its midpoint.
- `union` encloses both boxes. `subtract` keeps the first box. `intersect` uses the overlap, collapsing a disjoint axis to the midpoint of the gap. If only one box is known, intersection keeps that box.
- `repeat` is unbounded. Arbitrary `shape(fn)`, `invert` and `smooth_union` have no known layout box. Unknown boxes stay unknown through transforms and unions. Reading an unknown anchor uses the canvas box.

Separately from its box, a shape may carry a **reach**: a box or a ring outside which its distance is never less than the distance to the reach. Engines use it only for culling, never for `anchor`. Built-in shapes reach their own box, and the prelude transforms derive their reach from their arguments:

| Transform | Reach |
|---|---|
| `at`, `pin` | the inner reach, moved |
| `spin`, `around` | a ring around the origin, from the nearest to the farthest point of the inner reach |
| `mirror` | the inner box and its reflection |
| `scale` by a constant above 0 | the inner reach, scaled |
| `union` | the box around both reaches |
| `smooth_union` with a constant blend above 0 | the box around both reaches, widened by a quarter of the blend |
| `intersect`, `subtract` | the first shape's reach |
| `grow`, `outline` | the inner reach, widened by the amount the distance is reduced |

Any other shape, including every `shape(fn)`, has no reach.

## 3. Determinism
- Language values are IEEE-754 binary32. Operations are neither fused nor reordered. Angle reduction uses the wider intermediate described below.
- For a finite argument above 32768 radians in magnitude, sine and cosine first reduce the angle to a signed fraction of a turn. The three words in `INV_TAU` store the first 192 fractional bits of 1/(2*pi), most significant word first. For an absolute input `m * 2^(e-23)`, select the low 64 bits of `floor(2^(e+64-23)/(2*pi))`, multiply by the 24-bit significand `m` modulo 2^64 and interpret the product as a signed integer. Multiply by `TAU / 2^64` in binary64, round to binary32 and restore the input sign. This leaves about 40 fractional bits before rounding. Infinite arguments give NaN. Batches in the direct range skip this reduction. The tighter interval analysis uses endpoints only up to 8192 radians. The direct calculation from 8192 through 32768 has a maximum measured absolute error below 0.0000005 on the native reference.
- Native maths functions use the engine's own specified implementations, not the platform's. [float.rs](../src/tape/float.rs) defines them exactly, including every constant and the order of operations: range reduction followed by a fixed polynomial, using only `+ − × ÷`, `floor` and bit operations. `sin` and `cos` are within 10⁻⁷ of the true value for |x| ≤ 8192, `exp` and `log` within 2 units in the last place, `atan2` within 4, and `pow` within 8 × max(1, \|y · ln x\|).
- `min(a, b)` is `b` when `b < a` or `a` is NaN, and `a` otherwise. `max(a, b)` is `b` when `b > a` or `a` is NaN, and `a` otherwise. So NaN is ignored, and of two equal values, including `-0` and `0`, the first is kept.
- A path's distance is defined by [path.rs](../src/maths/path.rs), including its order of operations. Each piece's distance is held between the distance to the box around its points and the distance to its nearer end, using `max` then `min`. A closed path counts crossings of a ray towards +x only for points inside its box, splitting curves where they turn up or down and counting each piece from its start height up to, but not including, its end height.
- `hash` uses exact integer arithmetic on the bits of its input, never floating-point tricks like `fract(sin(x) * 43758)`, which magnify tiny hardware differences into completely different values. Every back end, including the GPU, must return **bit-identical** results from `hash`.
- `hash(pt)` is defined as: add `0.0` to each component (so `-0.0` becomes `0.0`), take the IEEE-754 bits `x` and `y` as unsigned 32-bit integers, compute `s(x ^ s(y ^ 0x9e3779b9))`, and return the top 24 bits divided by 2²⁴. `s` is the lowbias32 mixer: `h ^= h >> 16; h *= 0x7feb352d; h ^= h >> 15; h *= 0x846ca68b; h ^= h >> 16`, with multiplication wrapping modulo 2³².
- **The CPU reference engine is bit-exact**: the same file, inputs, time and size give identical pixels everywhere.
- **Other back ends** (SIMD, GPU, WebAssembly) must match the reference to within **1/255 per channel**.

## 4. Limits
Language limits apply to every file. The loader rejects files that exceed them.

| Limit | Value |
|---|---|
| Source size | 1,000,000 bytes |
| Parser nesting, expression tree depth and active evaluation depth | 256 each |
| Compilation work per invocation | 2,000,000 units by default |
| Estimated render memory per picture | 1 GiB by default |

Hosts supply `TIME` in the range 0 to 2^24 seconds. A host declining a render does not make the source invalid.

Rust hosts set both budgets with `load_with_limits(source, Limits { render_bytes, compile_work })`. JavaScript hosts use `fold.load(source, { renderBytes, compileWork })` with unsigned 32-bit integers. These settings belong to the picture and apply on recompilation. Rust `resize` and `zoom` return `Result<(), String>`. An error leaves the previous view available. The browser wrapper throws on refusal.

The work counter charges expression visits, scope sizes for statements and name lookups, closure captures, call setup and path traversal. Nested calls share the same counter. This approximates expansion cost. It does not meter every instruction or set a time limit.

The render estimate uses checked arithmetic for four full four-byte buffers plus one copy of the compiled steps and tile metadata per tile. Specialization can shrink the tape. Temporary allocations, additional kernels, PNG compression, thread stacks and host storage can increase actual memory use. The estimate covers the full canvas even for a band. Each worker has an independent picture. Hosts must manage aggregate memory, concurrency and timeouts for untrusted sources.

Rust callers can clone a `Cancellation::default()` token and call `cancel()` from another thread. `picture.frame_cancellable(time, &token)` checks before work and between tiles. Cancellation returns `None` and can invalidate the renderer cache. Easing already advanced stays advanced. Retry with a fresh token or use `frame`. The token is one-shot and does not interrupt compilation.

## 5. Host interface
```
load(source)            → scene, or errors
scene.inputs()          → name, type, default and (for nums) range of each input
scene.set(name, value)  → nums are clamped to their range; rgbas are made valid
scene.set_eased(name, value, seconds)
                        → the engine animates the input to its new value
scene.render(time, width, height) → straight sRGB pixels with linear alpha
scene.changed()         → the rectangles whose pixels differ from the previous render
```
- Rust packs pixels as `0xAARRGGBB`. Browser buffers use RGBA bytes. PNGs use RGBA when any pixel is translucent and RGB otherwise. The desktop viewer previews the picture over black.
- After the first render, every pixel outside `changed()` is identical to the previous render, so a host can copy or upload only those rectangles. Changes to alpha alone count.
- A num set to NaN takes the bottom of its range.
- `set_eased` moves an input from its current value to the new one along a smoothstep, starting at the next render. Each render adds the time since the previous render to `elapsed`, but only when `TIME` has moved forward, so a wrapped `TIME` pauses the change for one frame. With `t = min(elapsed / seconds, 1)` and `s = t * t * (3 - 2 * t)`, each channel is `from + (to - from) * s`, computed in that order in 32-bit floats, on the engine's channels: premultiplied linear light for rgbas. When `t` reaches 1 the input is exactly the new value. A `seconds` of zero, negative or NaN sets the value at once. `set`, or another `set_eased`, replaces a change still in progress.
- Hosts give and receive rgba inputs as sRGB with straight alpha, each channel from 0 to 1. The engine converts them to premultiplied linear light, as it does colour literals.
- Hosts track time in at least 64-bit, and pass `TIME` wrapped to at most 2¹⁶ seconds so that 32-bit precision holds.
- A scene with no `TIME` dependency and no changed inputs does not need to be re-rendered.

## 6. Optimisation
Engines may optimise freely, provided the pixels are identical (§3):
- evaluate each part once for everything it depends on: once per frame if it doesn't read `POS`, once per column if it reads only `POS.x`, and once per row if it reads only `POS.y`;
- skip tiles that interval arithmetic proves are constant, using shape bounds;
- prune shapes that cannot affect a tile, using their reach (§2.1);
- keep tiles that don't depend on `TIME` from one frame to the next, until an input changes;
- plan tiles that do depend on `TIME` again for short windows of time, so moving shapes are pruned from the tiles they cannot reach during each window;
- treat inputs as constants until the host first changes one, then as values within their declared ranges;
- recognise common prelude transforms (`at`, `spin`, `around`) and handle them natively.

### 6.1 Browser WebGPU

`Picture::gpu_program` in [gpu.rs](../src/tape/gpu.rs) splits the compiled tape by dependence on position. Rust evaluates uniform steps once per frame, including time and input values. The fragment shader evaluates the remaining steps for each pixel of a full-screen triangle. Bounds hints only guide the CPU tile renderer. Both paths use the same sRGB thresholds. GPU presentation premultiplies the result for the browser. Comparison readback uses straight RGBA.

The browser caches up to eight pipelines per device keyed by generated WGSL. Input updates reuse the pipeline. A change of pixel size can change the tape and triggers preparation again. The generator stops expanding shaders around 256 KiB to bound driver compilation work. This is a CPU fallback threshold and leaves the Fold language unchanged.

Before using a pipeline for a picture, the player compares an 8 by 8 sample at 0.375 seconds against Rust. A channel difference greater than one byte keeps the picture on CPU. Sampling can miss differences at other positions, times and input settings. The full-frame checks in [gpu.mjs](../tests/gpu.mjs) exercise those separately. During playback the player copies the GPU surface into the visible canvas without requesting pixel data in JavaScript.

## 7. Conformance
The test suite is the folder `tests/conformance`. It holds one small `.fld` file for every language feature and every load error, each with a reference beside it:
- a file that loads has a `.png` of the reference engine's pixels, rendered at the header's size with every input at its default;
- a file that fails to load has a `.txt` holding the exact error message.

A file renders at `TIME` 0 unless a line `// time <seconds>` gives another time. A back end conforms when it passes every test at its level (§3): the reference engine matches every PNG exactly, and other back ends match it to within 1/255 per channel.

The reference engine's runner is `cargo test --test conformance`. When a change is meant to alter pixels or messages, `FOLD_BLESS=1 cargo test --test conformance` rewrites the references, which are then checked by eye before they are committed.

