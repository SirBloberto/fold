const format = "rgba8unorm";
const pipelineLimit = 8;

export class Gpu {
    static async start() {
        const adapter = await navigator.gpu.requestAdapter();
        if (!adapter || adapter.info?.isFallbackAdapter) return null;
        return new Gpu(await adapter.requestDevice());
    }

    constructor(device) {
        this.device = device;
        this.pipelines = new Map();
        this.ready = true;
        this.tail = Promise.resolve();
        device.lost.then(() => this.disable());
        device.addEventListener("uncapturederror", (event) => {
            console.warn("Fold WebGPU error", event.error);
            this.disable();
        });
    }

    disable() {
        this.ready = false;
        this.pipelines.clear();
        this.surface = null;
    }

    async compile(code) {
        this.device.pushErrorScope("validation");
        const module = this.device.createShaderModule({ code });
        const error = await this.device.popErrorScope();
        if (error) throw new Error(error.message);
        return this.device.createRenderPipelineAsync({
            layout: "auto",
            vertex: { module, entryPoint: "vertex" },
            fragment: { module, entryPoint: "fragment", targets: [{ format }] },
        });
    }

    pipeline(code, current) {
        if (this.pipelines.has(code)) return this.pipelines.get(code);
        const pending = this.tail.then(async () => {
            if (!this.ready || !current()) return null;
            if (this.pipelines.has(code)) return this.pipelines.get(code);
            const pipeline = await this.compile(code);
            if (!this.ready || !current()) return null;
            this.pipelines.set(code, pipeline);
            if (this.pipelines.size > pipelineLimit) this.pipelines.delete(this.pipelines.keys().next().value);
            return pipeline;
        });
        this.tail = pending.then(() => {}, () => {});
        return pending;
    }

    async prepare(picture, current) {
        const { fold, id, width, height } = picture;
        const limits = this.device.limits;
        if (!this.ready || Math.max(width, height) > limits.maxTextureDimension2D) return null;
        const size = fold.wasm.wgsl(id);
        if (!size || size > limits.maxStorageBufferBindingSize) return null;
        const code = fold.message();
        const pipeline = await this.pipeline(code, current);
        if (!pipeline || !this.ready || !current()) return null;
        const pass = new Pass(this, pipeline, size);
        try {
            const ptr = fold.wasm.probe(id);
            if (!ptr) throw new Error("Missing Fold probe");
            const expected = fold.bytes(ptr + size, 256).slice();
            const actual = await pass.read(fold.bytes(ptr, size), 8, 8);
            if (!current() || !this.ready) {
                pass.destroy();
                return null;
            }
            if (expected.some((value, i) => Math.abs(value - actual[i]) > 1)) {
                throw new Error("WebGPU output differs from the Fold reference");
            }
            return pass;
        } catch (error) {
            pass.destroy();
            throw error;
        }
    }

    target(width, height) {
        if (!this.surface) {
            const canvas = new OffscreenCanvas(width, height);
            const context = canvas.getContext("webgpu");
            context.configure({ device: this.device, format, alphaMode: "premultiplied" });
            this.surface = { context, canvas };
        }
        const { canvas } = this.surface;
        if (canvas.width !== width) canvas.width = width;
        if (canvas.height !== height) canvas.height = height;
        return this.surface;
    }
}

class Pass {
    constructor(gpu, pipeline, size) {
        this.gpu = gpu;
        this.pipeline = pipeline;
        this.buffer = gpu.device.createBuffer({
            size, usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST,
        });
        this.group = gpu.device.createBindGroup({
            layout: pipeline.getBindGroupLayout(0),
            entries: [{ binding: 0, resource: { buffer: this.buffer } }],
        });
    }

    encode(params, texture) {
        const { device } = this.gpu;
        device.queue.writeBuffer(this.buffer, 0, params);
        const encoder = device.createCommandEncoder();
        const pass = encoder.beginRenderPass({
            colorAttachments: [{ view: texture.createView(), loadOp: "clear", storeOp: "store" }],
        });
        pass.setPipeline(this.pipeline);
        pass.setBindGroup(0, this.group);
        pass.draw(3);
        pass.end();
        return encoder;
    }

    draw(picture, canvas, time) {
        if (!this.gpu.ready) return false;
        const { fold, id, width, height } = picture;
        const ptr = fold.wasm.parameters(id, time, true);
        if (!ptr) return false;
        const surface = this.gpu.target(width, height);
        const cmd = this.encode(fold.bytes(ptr, this.buffer.size), surface.context.getCurrentTexture());
        this.gpu.device.queue.submit([cmd.finish()]);
        if (canvas.width !== width) canvas.width = width;
        if (canvas.height !== height) canvas.height = height;
        const context = canvas.getContext("2d");
        context.save();
        context.resetTransform();
        context.globalCompositeOperation = "copy";
        context.drawImage(surface.canvas, 0, 0);
        context.restore();
        return true;
    }

    async read(params, width, height) {
        const { device } = this.gpu;
        const size = [width, height];
        const bytesPerRow = Math.ceil(width / 64) * 256;
        const texture = device.createTexture({
            size, format, usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC,
        });
        const buffer = device.createBuffer({
            size: bytesPerRow * height, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ,
        });
        try {
            const cmd = this.encode(params, texture);
            cmd.copyTextureToBuffer({ texture }, { buffer, bytesPerRow }, size);
            device.queue.submit([cmd.finish()]);
            await buffer.mapAsync(GPUMapMode.READ);
            const bytes = new Uint8Array(buffer.getMappedRange());
            const result = new Uint8Array(width * height * 4);
            for (let y = 0; y < height; y++) {
                result.set(bytes.subarray(y * bytesPerRow, y * bytesPerRow + width * 4), y * width * 4);
            }
            return result;
        } finally {
            texture.destroy();
            buffer.destroy();
        }
    }

    destroy() {
        this.buffer.destroy();
    }
}
