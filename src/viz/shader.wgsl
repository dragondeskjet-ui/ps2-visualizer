struct Uniforms {
    view_proj: mat4x4<f32>,
    camera_right: vec4<f32>,
    camera_up: vec4<f32>,
    // sub_bass, bass, mids, highs
    audio: vec4<f32>,
    // time, beat, energy, preset (0.0, 1.0, 2.0)
    state: vec4<f32>,
    // 32 FFT spectrum bands packed into 8 vec4s
    bands: array<vec4<f32>, 8>,
};

@group(0) @binding(0)
var<uniform> u: Uniforms;

struct VertexInput {
    @location(0) quad_pos: vec2<f32>,
};

struct InstanceInput {
    // x = norm_idx (0..1), y = phase (0..TAU), z = layer (0..1), w = size_seed
    @location(1) seed: vec4<f32>,
    // x = theta, y = phi, z = speed, w = band_idx (0..31)
    @location(2) orbit: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec3<f32>,
    @location(2) alpha: f32,
};

fn get_band(idx: u32) -> f32 {
    let vec_i = idx / 4u;
    let comp_i = idx % 4u;
    let v = u.bands[vec_i];
    if (comp_i == 0u) { return v.x; }
    if (comp_i == 1u) { return v.y; }
    if (comp_i == 2u) { return v.z; }
    return v.w;
}

fn palette(t: f32, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    return a + b * cos(6.28318 * (c * t + d));
}

@vertex
fn vs_main(vert: VertexInput, inst: InstanceInput) -> VertexOutput {
    let time = u.state.x;
    let beat = u.state.y;
    let energy = u.state.z;
    let preset = u.state.w;

    let sub_bass = u.audio.x;
    let bass = u.audio.y;
    let mids = u.audio.z;
    let highs = u.audio.w;

    let band_idx = u32(clamp(inst.orbit.w, 0.0, 31.0));
    let band_val = get_band(band_idx);

    let idx = inst.seed.x;
    let phase = inst.seed.y;
    let layer = inst.seed.z;
    let size_seed = inst.seed.w;

    let theta0 = inst.orbit.x;
    let phi0 = inst.orbit.y;
    let speed = inst.orbit.z;

    var world_pos = vec3<f32>(0.0, 0.0, 0.0);
    var color = vec3<f32>(0.4, 0.8, 1.0);
    var p_size = 0.022 * size_seed;
    var alpha = 0.42;

    if (preset < 0.5) {
        // PRESET 1: PS2 Nebula Core (Emotion Engine sphere + tilted harmonic rings)
        if (layer < 0.48) {
            // Inner reactive core shell
            let spin = time * (0.35 + speed * 0.25 + bass * 0.4);
            let th = theta0 + spin;
            let ph = phi0 + sin(time * 0.7 + phase) * (0.12 + mids * 0.35);
            let radius = 0.95 + 0.35 * sin(phase * 3.0 + time) * 0.25
                + sub_bass * 0.42
                + band_val * 0.48
                + beat * 0.24;
            world_pos = vec3<f32>(
                sin(ph) * cos(th),
                cos(ph),
                sin(ph) * sin(th)
            ) * radius;

            color = mix(
                vec3<f32>(0.10, 0.52, 1.0),
                vec3<f32>(0.45, 0.90, 1.0),
                clamp(band_val + beat * 0.45, 0.0, 1.0)
            );
            p_size *= (0.85 + band_val * 0.65 + beat * 0.3);
            alpha = 0.34 + band_val * 0.26;
        } else if (layer < 0.82) {
            // Twin tilted PS2 orbital rings
            let ring_sign = select(-1.0, 1.0, layer < 0.65);
            let angle = theta0 + time * (0.55 + speed * 0.4) * ring_sign;
            let ring_r = 1.95 + sin(angle * 4.0 + time * 2.0) * (0.10 + mids * 0.30)
                + bass * 0.38
                + band_val * 0.42;
            let raw = vec3<f32>(
                cos(angle) * ring_r,
                sin(phase + time * 1.5) * (0.08 + highs * 0.18),
                sin(angle) * ring_r
            );
            // Tilt ring in 3D space
            let tilt = 0.52 * ring_sign;
            let ct = cos(tilt);
            let st = sin(tilt);
            world_pos = vec3<f32>(raw.x, raw.y * ct - raw.z * st, raw.y * st + raw.z * ct);

            color = mix(
                vec3<f32>(0.25, 0.42, 1.0),
                vec3<f32>(0.88, 0.42, 1.0),
                clamp(mids + highs * 0.5, 0.0, 1.0)
            );
            p_size *= (0.80 + highs * 0.60 + beat * 0.25);
            alpha = 0.36 + energy * 0.25;
        } else {
            // Ambient stardust halo
            let drift = theta0 + time * 0.12 * speed;
            let r = 2.6 + (layer - 0.82) * 11.0 + beat * 0.35;
            world_pos = vec3<f32>(
                sin(phi0) * cos(drift),
                cos(phi0) * 0.7,
                sin(phi0) * sin(drift)
            ) * r;
            color = vec3<f32>(0.42, 0.72, 1.0);
            p_size *= (0.55 + highs * 0.55);
            alpha = 0.26 + highs * 0.28;
        }
    } else if (preset < 1.5) {
        // PRESET 2: Cyber Vortex (3D hyper-spiral tunnel)
        let flow = fract(idx + time * (0.16 + energy * 0.28));
        let z = mix(7.5, -7.5, flow);
        let twist = theta0 + z * (0.65 + bass * 0.75) + time * 0.8 * speed;
        let radius = (0.75 + 2.2 * (1.0 - abs(z) * 0.08))
            * (0.85 + band_val * 0.7 + beat * 0.35);
        world_pos = vec3<f32>(
            cos(twist) * radius,
            sin(twist) * radius,
            z
        );
        color = palette(
            flow + time * 0.08 + band_val * 0.3,
            vec3<f32>(0.5, 0.5, 0.6),
            vec3<f32>(0.5, 0.5, 0.4),
            vec3<f32>(1.0, 1.0, 1.0),
            vec3<f32>(0.0, 0.33, 0.67)
        );
        p_size *= (0.90 + band_val * 0.9 + beat * 0.45);
        alpha = (1.0 - abs(z) / 8.0) * (0.45 + energy * 0.35);
    } else if (preset < 2.5) {
        // PRESET 3: Aurora Ribbon (flowing 3D harmonic waves)
        let x = (idx - 0.5) * 8.2;
        let lane = floor(layer * 5.0);
        let wave_t = time * (0.9 + lane * 0.15) + x * (0.65 + mids * 0.5);
        let y = sin(wave_t + phase * 0.5) * (0.65 + band_val * 1.25 + beat * 0.35)
            + (lane - 2.0) * 0.36;
        let z = cos(wave_t * 0.7 + lane * 1.3) * (0.9 + bass * 0.85)
            + sin(phase + time) * 0.28;
        world_pos = vec3<f32>(x, y, z);

        color = palette(
            idx * 0.8 + lane * 0.14 + time * 0.05,
            vec3<f32>(0.42, 0.55, 0.68),
            vec3<f32>(0.45, 0.45, 0.35),
            vec3<f32>(1.0, 1.0, 0.8),
            vec3<f32>(0.10, 0.45, 0.72)
        );
        p_size *= (0.85 + band_val * 0.75 + highs * 0.35);
        alpha = 0.36 + band_val * 0.30;
    } else {
        // PRESET 4: Quantum Galaxy (4-arm logarithmic spiral + supernova core)
        let arm = floor(layer * 4.0);
        let arm_angle = arm * 1.5707963;
        let r_norm = pow(idx, 0.78);
        let r = 0.22 + r_norm * (3.2 + sub_bass * 0.55 + beat * 0.30);
        let spiral = arm_angle + r * (1.35 + bass * 0.35) - time * (0.35 + energy * 0.35);
        let spread = (phase - 3.14159) * (0.11 + 0.14 * r_norm);
        let angle = spiral + spread;
        let y = sin(r * 2.2 - time * 1.4 + phase) * (0.14 + band_val * 0.55) * (1.0 - r_norm * 0.45);
        world_pos = vec3<f32>(cos(angle) * r, y, sin(angle) * r);

        let core_mix = clamp(1.0 - r_norm * 1.6, 0.0, 1.0);
        let outer_col = palette(
            r_norm * 0.6 + time * 0.06 + arm * 0.12,
            vec3<f32>(0.32, 0.48, 0.78),
            vec3<f32>(0.45, 0.40, 0.35),
            vec3<f32>(1.0, 1.0, 1.0),
            vec3<f32>(0.55, 0.72, 0.92)
        );
        color = mix(outer_col, vec3<f32>(1.0, 0.86, 0.62), core_mix * (0.6 + beat * 0.25));
        p_size *= (0.80 + band_val * 0.70 + core_mix * 0.30 + beat * 0.25);
        alpha = (0.30 + band_val * 0.30 + core_mix * 0.18) * (1.0 - r_norm * 0.2);
    }

    // Billboard expansion in camera space for sharp spherical glow
    let billboard_offset = u.camera_right.xyz * (vert.quad_pos.x * p_size)
        + u.camera_up.xyz * (vert.quad_pos.y * p_size);

    var out: VertexOutput;
    out.clip_position = u.view_proj * vec4<f32>(world_pos + billboard_offset, 1.0);
    out.uv = vert.quad_pos;
    out.color = color * (0.85 + beat * 0.35 + energy * 0.22);
    out.alpha = clamp(alpha, 0.0, 1.0);
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let dist_sq = dot(in.uv, in.uv);
    if (dist_sq >= 1.0) {
        discard;
    }

    // Smooth radial fade to zero at unit circle edge + crisp core
    let edge_fade = 1.0 - dist_sq;
    let corona = exp(-dist_sq * 5.2) * edge_fade;
    let core = exp(-dist_sq * 22.0);
    let final_color = in.color * corona + vec3<f32>(0.95, 0.98, 1.0) * (core * 0.42);
    let final_alpha = (corona * 0.75 + core * 0.42) * in.alpha;

    return vec4<f32>(final_color, clamp(final_alpha, 0.0, 1.0));
}
