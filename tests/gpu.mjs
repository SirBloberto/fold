import { Fold } from "../web/fold.js";

const scenes = `aurora blackhole bubbles clock contours eclipse engraving forest gauge gears glass
    kaleidoscope lava lighthouse mandala marble mercury neon opart ripples snowflake sun sunset torch truchet valley`.split(/\s+/);
const samples = {
    signed: "draw rgba(abs(atan2(POS.y, POS.x)) / TAU, clamp(POS.x / POS.y, 0, 1), 0, 1)",
    roots: "draw rgba(sqrt(POS.x), pow(abs(POS.y)/64, 1.7), 0, 1)",
    alpha: "draw #ff8000 * 0.5",
    hash: "draw rgba(hash(POS), hash(POS / 2), hash(POS + vec2(1, 0)), 1)",
    angle: "draw rgba(0.5 + sin(POS.x * 1000000000) * 0.5, 0.5 + cos(POS.y * 1000000000) * 0.5, 0, 1)",
    color: "let col = rgba(abs(POS.x / 128), 0.3, 0.7, 0.8)\ndraw rgba(col.b, col.r, col.g, col.a)",
    controls: "input t: 0..1 = 0.3\ndraw circle(30 + 10 * t) |> fill(#0077ff)",
};

function check(ok, reason) {
    if (!ok) throw new Error(reason);
}

function compare(a, b) {
    let max = 0;
    for (let i = 0; i < a.length; i++) max = Math.max(max, Math.abs(a[i] - b[i]));
    return max;
}

export async function verify(report) {
    const module = await WebAssembly.compileStreaming(fetch("../target/wasm32-unknown-unknown/web/fold_web.wasm"));
    const fold = await Fold.start(module);
    const gpu = await fold.gpu;
    check(gpu?.ready, "Hardware WebGPU is unavailable");
    const cpu = await Fold.start(module, { gpu: false });
    const canvas = document.createElement("canvas");
    const errors = [];
    for (const name of [...Object.keys(samples), ...scenes]) {
        const source = samples[name] ? "~fold v1 129x97\n" + samples[name]
            : await (await fetch(`../examples/${name}.fld`)).text();
        const p = fold.load(source);
        try {
            p.resize(129);
            const start = performance.now();
            check(await p.prepareGpu(), "GPU preparation refused");
            const ms = performance.now() - start;
            let max = 0;
            const pipeline = p.pass.pipeline;
            for (const t of [0, 0.33, 1.2, 8]) {
                if (name === "controls") p.set("t", t / 8);
                const ptr = fold.wasm.parameters(p.id, t, false);
                const actual = await p.pass.read(fold.bytes(ptr, p.pass.buffer.size), p.width, p.height);
                const expected = fold.bytes(fold.wasm.frame(p.id, t), actual.length);
                max = Math.max(max, compare(expected, actual));
                check(pipeline === p.pass.pipeline, "pipeline changed during playback");
            }
            check(max <= (name === "hash" ? 0 : 1), `maximum channel error ${max}`);
            check(p.drawGpu(canvas, 0.33), "GPU presentation failed");
            if (name === "alpha" || name === "controls") {
                const ref = cpu.load(source);
                const other = document.createElement("canvas");
                if (name === "controls") ref.set("t", 1);
                ref.draw(other, 0.33);
                const pixels = c => c.getContext("2d").getImageData(0, 0, c.width, c.height).data;
                check(compare(pixels(canvas), pixels(other)) <= 1, "canvas mismatch");
                ref.unload();
            }
            await report({ name, ms: Math.round(ms), max });
        } catch (error) {
            errors.push(name);
            await report({ name, error: error.message });
        } finally {
            p.unload();
        }
    }
    const invalid = fold.load("~fold v1 16x16\ndraw #ff0000");
    fold.message = () => "invalid shader";
    try {
        check(!await invalid.prepareGpu(), "invalid shader accepted");
        invalid.draw(canvas, 0);
        check(canvas.getContext("2d").getImageData(0, 0, 1, 1).data[0] === 255, "compile fallback");
    } finally {
        delete fold.message;
        invalid.unload();
    }
    const band = fold.load("~fold v1 16x18\ndraw #ff0000");
    band.band(16, 2);
    check(!await band.prepareGpu(), "band must use CPU");
    band.draw(canvas, 0);
    check(canvas.getContext("2d").getImageData(0, 17, 1, 1).data[0] === 255, "last band");
    band.unload();
    const p = fold.load("~fold v1 128x128\ndraw circle(12) |> fill(#ff0000)");
    check(await p.prepareGpu(), "device loss setup");
    const pipeline = p.pass.pipeline;
    p.resize(256);
    check(await p.prepareGpu(), "resize");
    p.resize(128);
    check(await p.prepareGpu() && p.pass.pipeline === pipeline, "cache miss returning to original view");
    p.zoom({ scale: 1.5, x: 2, y: 3 });
    check(await p.prepareGpu(), "zoom");
    const ptr = fold.wasm.parameters(p.id, 0, false);
    const zoomed = await p.pass.read(fold.bytes(ptr, p.pass.buffer.size), p.width, p.height);
    check(compare(zoomed, fold.bytes(fold.wasm.frame(p.id, 0), zoomed.length)) <= 1, "zoom mismatch");
    gpu.device.destroy();
    await gpu.device.lost;
    p.draw(canvas, 0);
    check(!p.pass && canvas.getContext("2d").getImageData(64, 64, 1, 1).data[0] === 255, "device loss fallback");
    p.unload();
    check(!errors.length, "Failures: " + errors.join(", "));
    await report("Passed");
}
