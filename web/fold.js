export class Fold {
    static async start(module, { gpu = true } = {}) {
        const instance = await WebAssembly.instantiate(module, {});
        const fold = new Fold(instance.exports);
        if (gpu && globalThis.navigator?.gpu && globalThis.OffscreenCanvas) {
            fold.gpu = import("./gpu.js").then(({ Gpu }) => Gpu.start()).catch(() => null);
            fold.gpu.then(renderer => {
                if (!renderer) fold.gpu = null;
                else renderer.device.lost.then(() => { fold.gpu = null; });
            });
        }
        return fold;
    }

    constructor(wasm) {
        this.wasm = wasm;
    }

    bytes(at, length) {
        return new Uint8Array(this.wasm.memory.buffer, at, length);
    }

    send(text) {
        const encoded = new TextEncoder().encode(text);
        if (encoded.length > 1_000_000) throw new RangeError("Input exceeds 1,000,000 bytes");
        const at = this.wasm.inbox(encoded.length);
        this.bytes(at, encoded.length).set(encoded);
    }

    message() {
        const bytes = this.bytes(this.wasm.message(), this.wasm.message_length());
        return new TextDecoder().decode(bytes);
    }

    load(source, limits) {
        const budget = [limits?.renderBytes, limits?.compileWork];
        if (limits && !budget.every(n => Number.isInteger(n) && n >= 0 && n <= 0xffffffff)) {
            throw new RangeError("Provide renderBytes and compileWork as unsigned 32-bit integers");
        }
        this.send(source);
        const id = limits ? this.wasm.load_with_limits(...budget) : this.wasm.load();
        if (id < 0) throw new Error(this.message());
        return new Picture(this, id);
    }
}

export class Picture {
    constructor(fold, id) {
        this.fold = fold;
        this.id = id;
        this.scale = 1;
        this.revision = 0;
    }

    get width() {
        return this.fold.wasm.width(this.id);
    }

    get height() {
        return this.fold.wasm.height(this.id);
    }

    inputs() {
        if (this.fold.wasm.inputs(this.id) === 0) return [];
        return this.fold.message().split("\n").map((line) => {
            const [name, kind, ...numbers] = line.split("\t");
            const values = numbers.map(Number);
            return kind === "num"
                ? { name, kind, lo: values[0], hi: values[1], value: values[2] }
                : { name, kind, value: values };
        });
    }

    set(name, value, seconds = 0) {
        this.fold.send(name);
        const failed = Array.isArray(value)
            ? this.fold.wasm.set_colour(this.id, ...value, seconds)
            : this.fold.wasm.set_num(this.id, value, seconds);
        if (failed < 0) throw new Error(this.fold.message());
    }

    resize(width) {
        const pixels = Math.max(1, Math.round(width));
        if (!Number.isFinite(pixels) || pixels > 0xffffffff) throw new RangeError("Invalid render width");
        const changed = pixels !== this.width;
        if (this.fold.wasm.resize(this.id, pixels) < 0) throw new Error(this.fold.message());
        if (changed || this.banded) this.resetGpu();
        this.banded = false;
    }

    zoom({ scale, x, y }) {
        if (this.fold.wasm.zoom(this.id, scale, x, y) < 0) throw new Error(this.fold.message());
        if (scale !== this.scale) this.resetGpu();
        this.scale = scale;
    }

    band(top, rows) {
        this.resetGpu();
        this.banded = true;
        this.top = Math.min(top >>> 0, this.height);
        this.rows = Math.min(rows >>> 0, this.height - this.top);
        this.fold.wasm.band(this.id, top, rows);
    }

    changes(time) {
        const length = this.fold.wasm.changes(this.id, time);
        return this.fold.bytes(this.fold.wasm.packed(this.id), length).slice();
    }

    resetGpu() {
        this.revision++;
        this.pass?.destroy();
        this.pass = null;
        this.pending = null;
    }

    prepareGpu() {
        if (!this.fold.gpu || this.banded || this.id < 0) return Promise.resolve(false);
        if (!this.pending) {
            const revision = this.revision;
            const current = () => revision === this.revision;
            this.pending = this.fold.gpu.then(async gpu => {
                if (!gpu?.ready || !current()) return false;
                const pass = await gpu.prepare(this, current);
                if (!current()) {
                    pass?.destroy();
                    return false;
                }
                this.pass = pass;
                return !!pass;
            }).catch(error => {
                console.warn("Fold using CPU", error);
                return false;
            });
        }
        return this.pending;
    }

    drawGpu(canvas, time) {
        if (!this.pass) {
            if (!this.pending && this.fold.gpu) this.prepareGpu();
            return false;
        }
        try {
            if (this.pass.draw(this, canvas, time)) return true;
        } catch (error) {
            console.warn("Fold using CPU", error);
        }
        this.pass.destroy();
        this.pass = null;
        this.pending = Promise.resolve(false);
        return false;
    }

    draw(canvas, time) {
        if (this.drawGpu(canvas, time)) return;
        const { width, height } = this;
        if (canvas.width !== width || canvas.height !== height) {
            canvas.width = width;
            canvas.height = height;
        }
        const rows = this.banded ? this.rows : height;
        if (!rows) return;
        const at = this.fold.wasm.frame(this.id, time);
        const pixels = new Uint8ClampedArray(this.fold.wasm.memory.buffer, at, width * rows * 4);
        canvas.getContext("2d").putImageData(new ImageData(pixels, width, rows), 0, this.banded ? this.top : 0);
    }

    unload() {
        if (this.id < 0) return;
        this.resetGpu();
        this.fold.wasm.unload(this.id);
        this.id = -1;
    }
}
