import assert from "node:assert/strict";
import { Gpu } from "../web/gpu.js";

const gpu = new Gpu({ lost: new Promise(() => {}), addEventListener() {} });
const calls = [];
const live = () => true;
let release;
gpu.compile = async code => {
    calls.push(code);
    if (code === "bad") throw new Error("compile failed");
    if (code === "slow") await new Promise(resolve => { release = resolve; });
    return { code };
};

const warm = await gpu.pipeline("warm", live);
let active = true;
const slow = gpu.pipeline("slow", () => active);
await Promise.resolve();
const edits = Array.from({ length: 12 }, (_, i) => gpu.pipeline(String(i), () => active));
active = false;
assert.equal(await gpu.pipeline("warm", live), warm);
release();
assert.equal(await slow, null);
assert.ok((await Promise.all(edits)).every(value => value === null));
assert.deepEqual([...gpu.pipelines.keys()], ["warm"]);

await assert.rejects(gpu.pipeline("bad", live), /compile failed/);
const [a, b] = await Promise.all([gpu.pipeline("shared", live), gpu.pipeline("shared", live)]);
assert.equal(a, b);
assert.deepEqual(calls, ["warm", "slow", "bad", "shared"]);
for (let i = 0; i < 10; i++) await gpu.pipeline(String(i), live);
assert.equal(gpu.pipelines.size, 8);
assert.ok(!gpu.pipelines.has("warm"));
