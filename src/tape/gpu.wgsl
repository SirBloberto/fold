@group(0) @binding(0) var<storage, read> data: array<f32>;

@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    return vec4f(p[i], 0, 1);
}

fn special(bits: u32) -> f32 {
    return bitcast<f32>(bits);
}

fn nan(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7fffffffu) > 0x7f800000u;
}

fn negative(x: f32) -> bool {
    return bitcast<i32>(x) < 0;
}

fn bound(x: f32, lo: f32, hi: f32) -> f32 {
    return select(select(x, hi, x > hi), lo, x < lo);
}

fn scramble(v: u32) -> u32 {
    let a = (v ^ (v >> 16u)) * 0x7feb352du;
    let b = (a ^ (a >> 15u)) * 0x846ca68bu;
    return b ^ (b >> 16u);
}

fn canonical(x: f32) -> u32 {
    return select(bitcast<u32>(x), 0u, x == 0.0);
}

fn hash(x: f32, y: f32) -> f32 {
    let bits = scramble(canonical(x) ^ scramble(canonical(y) ^ 0x9e3779b9u));
    return f32(bits >> 8u) / 16777216.0;
}

fn high_product(x: u32, y: u32) -> u32 {
    let a = x >> 16u;
    let b = x & 65535u;
    let c = y >> 16u;
    let d = y & 65535u;
    let t = a*d + ((b*d) >> 16u);
    return a*c + (t >> 16u) + (((t & 65535u) + b*c) >> 16u);
}

fn reduce_angle(x: f32) -> f32 {
    let inv = array(0u, 0u, 0x28be60dbu, 0x9391054au, 0x7f09d5f4u, 0x7d4d3770u, 0x36d8a566u, 0x4f10e410u);
    let bits = bitcast<u32>(abs(x));
    if bits >= 0x7f800000u { return special(0x7fc00000u); }
    let m = (bits & 0x7fffffu) | 0x800000u;
    let end = (bits >> 23u) - 86u;
    let j = 2u + (end - 1u) / 32u;
    let shift = 31u - (end - 1u) % 32u;
    var lo = inv[j] >> shift;
    var hi = inv[j - 1u] >> shift;
    if shift != 0u {
        lo |= inv[j - 1u] << (32u - shift);
        hi |= inv[j - 2u] << (32u - shift);
    }
    let upper = bitcast<i32>(hi*m + high_product(lo, m));
    let turns = f32(upper) + f32(lo*m) / 4294967296.0;
    return sign(x) * (turns * (6.283185307179586 / 4294967296.0));
}

fn wave(x: f32, quarter: f32) -> f32 {
    var v = x;
    if abs(x) > 32768.0 { v = reduce_angle(x); }
    let k = floor(v * 0.6366197723675814f + 0.5);
    let r = ((v - k * 1.5703125) - k * 4.837513e-4) - k * 7.54979e-8;
    let z = r*r;
    let s = ((-1.9515296e-4*z + 8.332161e-3)*z - 1.6666655e-1)*z*r + r;
    let c = ((2.4433157e-5*z - 1.3887316e-3)*z + 4.1666646e-2)*z*z - 0.5*z + 1.0;
    let q = k + quarter;
    let turn = q - 4.0*floor(q*0.25);
    let y = select(s, c, turn == 1.0 || turn == 3.0);
    return select(y, -y, turn >= 2.0);
}

fn pow2(n: f32) -> f32 {
    return bitcast<f32>(bitcast<u32>(n + 8388735.0) << 23u);
}

fn exponential(value: f32) -> f32 {
    if nan(value) { return value; }
    let x = bound(value, -104.0, 89.0);
    let k = floor(x * 1.4426950408889634f + 0.5);
    let r = (x - k*0.6933594) - k*(-2.1219444e-4);
    let z = r*r;
    let p = (((((1.9875691e-4*r + 1.3982e-3)*r + 8.333452e-3)*r + 4.1665796e-2)*r + 1.6666666e-1)*r + 0.5)*z + r + 1.0;
    let h = floor(k*0.5);
    return p * pow2(h) * pow2(k-h);
}

fn logarithm(x: f32) -> f32 {
    if x == 0.0 { return special(0xff800000u); }
    if bitcast<u32>(x) >= 0x7f800000u { return x; }
    let tiny = x < 1.17549435e-38f;
    let bits = bitcast<u32>(select(x, x * 8388608.0, tiny));
    let m = bitcast<f32>((bits & 0x007fffffu) | 0x3f800000u);
    let big = m > 1.4142135623730951f;
    let e = f32((bits >> 23u) & 255u) - 127.0 + select(0.0,1.0,big) - select(0.0,23.0,tiny);
    let f = select(m,m*0.5,big) - 1.0;
    let z = f*f;
    let p = ((((((((7.0376836e-2*f - 1.151461e-1)*f + 1.1676999e-1)*f - 1.2420141e-1)*f + 1.4249323e-1)*f - 1.6668057e-1)*f + 2.0000715e-1)*f - 2.4999994e-1)*f + 3.333333e-1)*f*z;
    return f + (p + (-2.1219444e-4)*e - 0.5*z) + 0.6933594*e;
}

fn power(x: f32, y: f32) -> f32 {
    if y == 0.0 || x == 1.0 { return 1.0; }
    if nan(x) || nan(y) { return special(0x7fc00000u); }
    let whole = floor(y) == y;
    if x < 0.0 && !whole { return special(0x7fc00000u); }
    let odd = whole && floor(y*0.5)*2.0 != y;
    let r = exponential(y * logarithm(abs(x)));
    return select(r, -r, negative(x) && odd);
}

fn angle(y: f32, x: f32) -> f32 {
    if nan(x) || nan(y) { return special(0x7fc00000u); }
    let big = max(abs(x), abs(y));
    let small = min(abs(x), abs(y));
    var t = 0.0;
    if big != 0.0 {
        if big == small { t = 1.0; } else { t = small / big; }
    }
    let far = t > 0.41421357;
    let u = select(t, (t-1.0)/(t+1.0), far);
    let z = u*u;
    let p = (((8.0537445e-2*z - 1.3877686e-1)*z + 1.9977711e-1)*z - 3.333295e-1)*z*u + u;
    let a = select(p, p + 0.7853981633974483f, far);
    let b = select(a, 1.5707963267948966f - a, abs(y) > abs(x));
    let c = select(b, 3.141592653589793f - b, negative(x));
    return select(c, -c, negative(y));
}

fn linearize(c: f32) -> f32 {
    if nan(c) { return c; }
    if c <= 0.04045 { return c / 12.92; }
    return power((c+0.055)/1.055, 2.4);
}

fn encode(x: f32) -> f32 {
    if nan(x) { return x; }
    if x <= 0.0031308 { return x * 12.92; }
    return 1.055 * power(x, 1.0f/2.4f) - 0.055;
}

fn channel(x: f32) -> f32 {
    var low = 0u;
    for (var bit = 128u; bit != 0u; bit >>= 1u) {
        let n = low + bit;
        low = select(low, n, x >= data[5u+n]);
    }
    return f32(low) / 255.0;
}

@fragment fn fragment(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let size = vec2f(data[0], data[1]);
    let center = vec2f(data[3], data[4]);
    let sample_at = select(pixel.xy, floor(pixel.xy * size / 8.0) + 0.5, data[5] == 2.0);
    let color = paint((sample_at - size*0.5)*data[2] + center);
    let a = min(color.a, 1.0);
    let alpha = floor(a*255.0 + 0.5) / 255.0;
    if !(alpha > 0.0) { return vec4f(0); }
    let rgb = color.rgb / a;
    let straight = vec3f(channel(rgb.x), channel(rgb.y), channel(rgb.z));
    return vec4f(select(straight, straight * alpha, data[5] == 1.0), alpha);
}
