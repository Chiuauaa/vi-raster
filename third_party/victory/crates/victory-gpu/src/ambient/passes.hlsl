// The stand-in's passes (`ambient.rs`). Each part is compiled on its own,
// with `#define <PART>`, as cs_5_1 by Microsoft's compiler (`D3DCompile`;
// under Wine its d3dcompiler_47, as docs/running-gta6.md asks: Wine's own
// puts no root signature in the code and lacks `isnan`).
#define RS "RootConstants(num32BitConstants=24, b0), DescriptorTable(SRV(t0)), DescriptorTable(UAV(u0)), UAV(u1), UAV(u2), UAV(u3), UAV(u4), UAV(u5), UAV(u6)"
#define CX 64
#define CY 36
#define CELLS (CX * CY)
#define PX 160
#define PY 90
#define PI 3.14159265
#define HALF_PI 1.57079633
cbuffer Set : register(b0) {
    float level; float constant; float strength; float radius;
    float near; float tan_y; uint width; uint height;
    float follow; float most; float air; uint probe;
    float jump; float fresh; float dt; float least;
    // The occlusion over the stand-in (0: none), its reach in metres; the
    // share of the way the cells' own means go this frame (0: not kept),
    // and how far outside what the cells around hold now a cell's mean may
    // stay (a factor); texels of the occlusion: a texel is `ao_scale` pixels
    // wide, `ao_width` x `ao_height` of them.
    float ao; float ao_radius; float smooth; float spread;
    // Occluders in front along the view count less by `1 + ao_thin` (0: as before).
    uint ao_scale; uint ao_width; uint ao_height; float ao_thin;
};
Texture2D<float> depth : register(t0);
// Cells: the light they send out (then, at CELLS, the slow mean), from
// CELLS + 1 on where they are.
RWStructuredBuffer<float4> cells : register(u1);
// Three a point: red, green and blue, each a mean and a direction.
RWStructuredBuffer<float4> points : register(u2);
// For the light probe (`crate::lightprobe`): sampled pixels, and the sums of
// what the title's resolve left, what was found and what was written.
RWByteAddressBuffer stats : register(u3);
// The cells as this frame shows them, when their means are kept.
RWStructuredBuffer<float4> raw : register(u4);
// How open each texel of the occlusion is (low 10 bits, 0..1023) and its
// depth in metres (the float's other bits): as found, then blurred.
RWStructuredBuffer<uint> occlusion : register(u5);
RWStructuredBuffer<uint> occlusion_blurred : register(u6);
static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);

// The point seen at a texel, in metres from the eye (x right, y up, z away).
float3 seen(int2 p, float2 size) {
    float d = depth.Load(int3(clamp(p, int2(0, 0), int2(size) - 1), 0));
    float z = min(near / max(d, 1e-7), 1000.0);
    float2 ndc = (float2(p) + 0.5) / size * 2.0 - 1.0;
    return float3(ndc.x * tan_y * size.x / size.y * z, -ndc.y * tan_y * z, z);
}

// The surface's normal at a texel, toward the eye, from its neighbours on
// the side whose depth is nearer its own.
float3 normal_at(int2 p, float3 c, float2 size) {
    float3 l = seen(p + int2(-1, 0), size), r = seen(p + int2(1, 0), size);
    float3 u = seen(p + int2(0, -1), size), d = seen(p + int2(0, 1), size);
    float3 dx = abs(l.z - c.z) < abs(r.z - c.z) ? c - l : r - c;
    float3 dy = abs(u.z - c.z) < abs(d.z - c.z) ? c - u : d - c;
    float3 n = normalize(cross(dy, dx) + float3(0, 0, -1e-9));
    if (dot(n, c) > 0.0) n = -n;
    return n;
}

uint pack_open(float open, float z) {
    return (asuint(z) & ~1023u) | uint(saturate(open) * 1023.0 + 0.5);
}
float open_of(uint v) {
    return float(v & 1023u) / 1023.0;
}
float z_of(uint v) {
    return asfloat(v & ~1023u);
}

#ifdef KEEP
RWTexture2D<float3> radiance : register(u0);
[RootSignature(RS)]
[numthreads(8, 4, 1)]
void keep(uint3 at : SV_DispatchThreadID) {
    uint w, h;
    radiance.GetDimensions(w, h);
    float3 sum = 0;
    for (uint y = 0; y < 5; y++) for (uint x = 0; x < 5; x++) {
        uint2 p = uint2((float2(at.xy) + (float2(x, y) + 0.5) / 5.0) * float2(w, h) / float2(CX, CY));
        float3 c = max(radiance[p], 0.0);
        c = any(isnan(c)) || any(isinf(c)) ? 0.0 : c;
        // Lamps and glints count, but not for everything.
        sum += c / max(1.0, dot(c, LUMA) / 20.0);
    }
    float4 kept = float4(sum / 25.0, 1.0);
    if (smooth > 0.0) {
        raw[at.y * CX + at.x] = kept;
    } else {
        cells[at.y * CX + at.x] = kept;
    }
}
// Each cell's own mean: a share of the way to what it shows now, from no
// further than `spread` times outside what it and the cells around show now
// (so what moved across the screen as the view turned is not dragged along).
[RootSignature(RS)]
[numthreads(8, 4, 1)]
void smooth_cells(uint3 at : SV_DispatchThreadID) {
    uint i = at.y * CX + at.x;
    float3 now = raw[i].rgb;
    float3 lo = now, hi = now;
    for (int dy = -1; dy <= 1; dy++) for (int dx = -1; dx <= 1; dx++) {
        int2 q = clamp(int2(at.xy) + int2(dx, dy), int2(0, 0), int2(CX - 1, CY - 1));
        float3 n = raw[q.y * CX + q.x].rgb;
        lo = min(lo, n);
        hi = max(hi, n);
    }
    float4 was = cells[i];
    float3 held = clamp(was.rgb, lo / spread, hi * spread);
    cells[i] = float4(was.a > 0.0 ? lerp(held, now, smooth) : now, 1.0);
}
[RootSignature(RS)]
[numthreads(1, 1, 1)]
void mean() {
    float3 sum = 0;
    for (uint i = 0; i < CELLS; i++) sum += cells[i].rgb;
    float4 was = cells[CELLS];
    float3 now = sum / CELLS;
    // (`jump` > 0: a change of more than that factor either way is
    // followed at once, as a new room is.)
    float a = max(dot(now, LUMA), 1e-5), b = max(dot(was.rgb, LUMA), 1e-5);
    bool jumped = jump > 0.0 && max(a / b, b / a) > jump;
    // Its fourth part: seconds since the light around last jumped (from
    // 0.001; 0: nothing kept yet).
    float age = was.a > 0.0 && !jumped ? was.a + dt : 0.001;
    cells[CELLS] = float4(was.a > 0.0 ? lerp(was.rgb, now, jumped ? 1.0 : follow) : now, age);
}
#endif

#ifdef PLACE
[RootSignature(RS)]
[numthreads(8, 4, 1)]
void place(uint3 at : SV_DispatchThreadID) {
    float2 size = float2(width, height);
    float3 p = seen(int2((float2(at.xy) + 0.5) * size / float2(CX, CY)), size);
    cells[CELLS + 1 + at.y * CX + at.x] = float4(p, p.z * p.z);
}
#endif

#ifdef GATHER
[RootSignature(RS)]
[numthreads(8, 2, 1)]
void gather(uint3 at : SV_DispatchThreadID) {
    float2 size = float2(width, height);
    float3 p = seen(int2((float2(at.xy) + 0.5) * size / float2(PX, PY)), size);
    float r2 = 0.25 + 0.0025 * p.z * p.z;
    float whole = 0;
    float3 toward = 0, light = 0, red = 0, green = 0, blue = 0;
    for (uint i = 0; i < CELLS; i++) {
        float4 c = cells[CELLS + 1 + i];
        float3 L = cells[i].rgb;
        float3 d = c.xyz - p;
        float dd = dot(d, d);
        float w = c.w / (dd + r2);
        float3 dir = d / sqrt(dd + 0.25 * r2);
        whole += w;
        toward += w * dir;
        light += w * L;
        red += w * L.r * dir;
        green += w * L.g * dir;
        blue += w * L.b * dir;
    }
    whole = max(whole, 1e-6);
    light /= whole;
    toward /= whole;
    uint at0 = (at.y * PX + at.x) * 3;
    points[at0] = float4(red / whole - light.r * toward, light.r);
    points[at0 + 1] = float4(green / whole - light.g * toward, light.g);
    points[at0 + 2] = float4(blue / whole - light.b * toward, light.b);
}
#endif

#ifdef OCCLUDE
#define SLICES 2
#define STEPS 4
// How much of the sky above a texel's surface its surroundings leave open,
// cosine-weighted, by the horizons on both sides of SLICES planes through
// the view (as ground-truth ambient occlusion, Jimenez et al. 2016, and
// Intel's XeGTAO, MIT, have it), STEPS depths a side. Which planes and
// which steps turns with the texel in 4x4 blocks; the blur evens it out.
float arc(float h, float n) {
    return 0.25 * (-cos(2.0 * h - n) + cos(n) + 2.0 * h * sin(n));
}
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void occlude(uint3 at : SV_DispatchThreadID) {
    if (at.x >= ao_width || at.y >= ao_height) return;
    float2 size = float2(width, height);
    int2 p = min(int2(at.xy * ao_scale + ao_scale / 2), int2(size) - 1);
    float3 c = seen(p, size);
    float px = ao_radius * size.y / (2.0 * tan_y * c.z);
    float open = 1.0;
    if (c.z < 400.0 && px >= 2.0) {
        px = min(px, 128.0);
        float3 n = normal_at(p, c, size);
        float3 v = normalize(-c);
        uint k = (at.x & 3) + 4 * (at.y & 3);
        float turn = (float((k * 7) & 15) + 0.5) / 16.0;
        float jit = (float((k * 5 + 3) & 15) + 0.5) / 16.0;
        float range = 0.615 * ao_radius;
        float fall_mul = -1.0 / range, fall_add = (ao_radius - range) / range + 1.0;
        float seen_open = 0.0, whole = 0.0;
        for (int s = 0; s < SLICES; s++) {
            float phi = (float(s) + turn) * PI / SLICES;
            float2 omega = float2(cos(phi), -sin(phi));
            float3 dir = float3(omega.x, -omega.y, 0.0);
            float3 ortho = dir - dot(dir, v) * v;
            float3 axis = normalize(cross(ortho, v));
            float3 pn = n - axis * dot(n, axis);
            float pn_len = max(length(pn), 1e-4);
            float cos_n = saturate(dot(pn, v) / pn_len);
            float ang = (dot(ortho, pn) < 0.0 ? -1.0 : 1.0) * acos(cos_n);
            float low0 = cos(ang + HALF_PI), low1 = cos(ang - HALF_PI);
            float h0c = low0, h1c = low1;
            for (int j = 0; j < STEPS; j++) {
                float t = (float(j) + jit) / STEPS;
                int2 o = int2(round(omega * (1.0 + t * t * (px - 1.0))));
                float3 d0 = seen(p + o, size) - c;
                float3 d1 = seen(p - o, size) - c;
                float l0 = max(length(d0), 1e-6), l1 = max(length(d1), 1e-6);
                // The falloff over a distance whose part along the view is
                // stretched: thin things in front (grass) fade sooner.
                float3 thin = float3(1.0, 1.0, 1.0 + ao_thin);
                float f0 = length(d0 * thin), f1 = length(d1 * thin);
                h0c = max(h0c, lerp(low0, dot(d0, v) / l0, saturate(f0 * fall_mul + fall_add)));
                h1c = max(h1c, lerp(low1, dot(d1, v) / l1, saturate(f1 * fall_mul + fall_add)));
            }
            float h0 = -acos(clamp(h1c, -1.0, 1.0));
            float h1 = acos(clamp(h0c, -1.0, 1.0));
            h0 = ang + clamp(h0 - ang, -HALF_PI, HALF_PI);
            h1 = ang + clamp(h1 - ang, -HALF_PI, HALF_PI);
            // As a share of what an open slice gives (1 facing the eye).
            float all = arc(ang - HALF_PI, ang) + arc(ang + HALF_PI, ang);
            seen_open += pn_len * saturate((arc(h0, ang) + arc(h1, ang)) / max(all, 1e-4));
            whole += pn_len;
        }
        open = pow(saturate(seen_open / max(whole, 1e-6)), ao);
    }
    occlusion[at.y * ao_width + at.x] = pack_open(open, c.z);
}
#endif

#ifdef BLUR
// 5x5 texels (half weight on the edge: each of the 4x4 turns counts the
// same), those at another depth left out.
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void blur(uint3 at : SV_DispatchThreadID) {
    if (at.x >= ao_width || at.y >= ao_height) return;
    float z = z_of(occlusion[at.y * ao_width + at.x]);
    float sum = 0.0, whole = 0.0;
    for (int dy = -2; dy <= 2; dy++) for (int dx = -2; dx <= 2; dx++) {
        int2 q = clamp(int2(at.xy) + int2(dx, dy), int2(0, 0), int2(ao_width, ao_height) - 1);
        uint v = occlusion[q.y * ao_width + q.x];
        float w = (abs(dx) == 2 ? 0.5 : 1.0) * (abs(dy) == 2 ? 0.5 : 1.0);
        w *= saturate(1.0 - abs(z_of(v) - z) / (0.05 * z));
        sum += w * open_of(v);
        whole += w;
    }
    occlusion_blurred[at.y * ao_width + at.x] = pack_open(sum / max(whole, 1e-6), z);
}
#endif

#ifdef AIR
RWTexture3D<float3> scattered : register(u0);
// No more than a multiple of the light around: of the room as the last
// seconds showed it, and of the surface seen in this direction (towards a
// window the air outside may be as bright as the sky is).
[RootSignature(RS)]
[numthreads(8, 8, 2)]
void clear_air(uint3 at : SV_DispatchThreadID) {
    uint w, h, d;
    scattered.GetDimensions(w, h, d);
    if (at.x >= w || at.y >= h || at.z >= d) return;
    uint2 q = min(uint2((float2(at.xy) + 0.5) / float2(w, h) * float2(PX, PY)), uint2(PX - 1, PY - 1));
    uint at0 = (q.y * PX + q.x) * 3;
    float3 seen_there = float3(points[at0].w, points[at0 + 1].w, points[at0 + 2].w);
    float far = float(at.z) / float(d);
    float cap = air * lerp(dot(cells[CELLS].rgb, LUMA), dot(seen_there, LUMA), far);
    float3 c = scattered[at];
    float has = dot(c, LUMA);
    if (has > cap) scattered[at] = c * (cap / has);
}
#endif

#ifdef RAISE
RWTexture2D<uint> light : register(u0);
float3 unpack(uint v) {
    return float3(v & 511, (v >> 9) & 511, (v >> 18) & 511) * exp2(float(v >> 27) - 24.0);
}
uint pack(float3 c) {
    c = clamp(c, 0.0, 65408.0);
    float top = max(c.r, max(c.g, c.b));
    int e = clamp(int(floor(log2(max(top, 1e-9)))) + 16, 0, 31);
    float scale = exp2(float(24 - e));
    if (top * scale >= 511.5) { e = min(e + 1, 31); scale = exp2(float(24 - e)); }
    uint3 m = min(uint3(c * scale + 0.5), 511u);
    return m.r | (m.g << 9) | (m.b << 18) | (uint(e) << 27);
}
// The blurred occlusion at a pixel, between the four texels around, those
// at its own depth first.
float shut_at(int2 p, float z) {
    float2 g = (float2(p) + 0.5) / float(ao_scale) - 0.5;
    int2 g0 = int2(floor(g));
    float2 f = g - float2(g0);
    float sum = 0.0, whole = 0.0;
    for (int k = 0; k < 4; k++) {
        int2 q = clamp(g0 + int2(k & 1, k >> 1), int2(0, 0), int2(ao_width, ao_height) - 1);
        uint v = occlusion_blurred[q.y * ao_width + q.x];
        float2 b = float2(k & 1 ? f.x : 1 - f.x, k >> 1 ? f.y : 1 - f.y);
        float w = (b.x * b.y + 1e-3) / (0.02 + abs(z_of(v) - z) / z);
        sum += w * open_of(v);
        whole += w;
    }
    return sum / whole;
}
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void raise(uint3 at : SV_DispatchThreadID) {
    float2 size = float2(width, height);
    if (at.x >= width || at.y >= height) return;
    int2 p = int2(at.xy);
    float3 c = seen(p, size);
    float3 n = normal_at(p, c, size);
    // How open it is (as in beloooo's cd9f78ce).
    float open = 1.0;
    float px = min(radius * size.y / (2.0 * tan_y * c.z), 128.0);
    float noise = frac(52.9829189 * frac(dot(float2(p), float2(0.06711056, 0.00583715))));
    if (strength > 0.0 && px >= 1.5 && c.z < 400.0) {
        float sum = 0.0;
        const int N = 12;
        for (int i = 0; i < N; i++) {
            float a = i * 2.399963 + noise * 6.2831853;
            float2 o = float2(cos(a), sin(a)) * (sqrt((i + 0.5) / N) * px);
            float3 v = seen(p + int2(round(o)), size) - c;
            float vv = dot(v, v);
            float over = dot(v, n) - 0.004 * c.z - 0.005;
            sum += max(over, 0.0) / sqrt(vv + 1e-6) * saturate(1.0 - vv / (radius * radius));
        }
        open = saturate(1.0 - strength * 2.0 * sum / N);
    }
    float3 found;
    if (constant > 0.0) {
        found = float3(1.0, 0.98, 0.94) * constant * open;
        if (ao > 0.0) found *= shut_at(p, c.z);
        light[p] = pack(found);
        return;
    }
    // Between the four points around, those at its own depth first; which
    // four is dithered a little.
    float2 g = (float2(p) + 0.5) / size * float2(PX, PY) - 0.5 + (noise - 0.5) * 0.5;
    int2 g0 = int2(floor(g));
    float2 f = g - float2(g0);
    float4 sr = 0, sg = 0, sb = 0;
    float sum = 0;
    for (int k = 0; k < 4; k++) {
        int2 q = clamp(g0 + int2(k & 1, k >> 1), int2(0, 0), int2(PX, PY) - 1);
        float z = seen(int2((float2(q) + 0.5) * size / float2(PX, PY)), size).z;
        float2 b = float2(k & 1 ? f.x : 1 - f.x, k >> 1 ? f.y : 1 - f.y);
        float w = (b.x * b.y + 1e-3) / (0.02 + abs(z - c.z) / c.z);
        uint at0 = (q.y * PX + q.x) * 3;
        sr += w * points[at0];
        sg += w * points[at0 + 1];
        sb += w * points[at0 + 2];
        sum += w;
    }
    float3 all = float3(sr.w, sg.w, sb.w) / sum;
    found = all + 1.2 * float3(dot(sr.xyz, n), dot(sg.xyz, n), dot(sb.xyz, n)) / sum;
    found = clamp(found, 0.2 * all, 2.5 * all);
    found = lerp(found, cells[CELLS].rgb, 0.2) * level * open;
    // The occlusion of the surroundings: on the stand-in only.
    if (ao > 0.0) found *= shut_at(p, c.z);
    float3 was = unpack(light[p]);
    float left = dot(was, LUMA);
    // Magenta (green far below red and blue) is what the probes' memory held, not light.
    if (was.g < 0.5 * min(was.r, was.b) && max(was.r, was.b) > 0.02) was = 0.0;
    // What the program left counts as far as it can be true: the sky's light
    // outdoors, not the blocks of other memory.
    // For `fresh` seconds after the light around jumped (a new room) the
    // title's leftover counts for no more than the estimate, then up to
    // `most` times it again: its history holds the place before.
    float bound = fresh > 0.0 ? lerp(1.0, most, saturate(cells[CELLS].a / fresh)) : most;
    float top = max(dot(found, LUMA) * bound, 1e-6);
    float has = dot(was, LUMA);
    was *= min(1.0, top / max(has, 1e-6));
    float3 written = max(was, found * least);
    light[p] = pack(written);
    if (probe != 0 && (at.x & 15) == 0 && (at.y & 15) == 0) {
        uint ignored;
        stats.InterlockedAdd(0, 1, ignored);
        stats.InterlockedAdd(4, uint(min(left, 1000.0) * 256.0), ignored);
        stats.InterlockedAdd(8, uint(min(dot(found, LUMA), 1000.0) * 256.0), ignored);
        stats.InterlockedAdd(12, uint(min(dot(written, LUMA), 1000.0) * 256.0), ignored);
    }
}
#endif
