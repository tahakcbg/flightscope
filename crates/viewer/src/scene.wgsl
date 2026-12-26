struct Scene {
    view_projection: mat4x4f,
    viewport: vec2f,
    line_width: f32,
    played: u32,
    floor_z: f32,
    grid_step: f32,
    fade_near: f32,
    fade_far: f32,
    grid_min: vec2f,
    grid_max: vec2f,
    grid_phase: vec2f,
    marker_radius: f32,
    played_share: f32,
    background: vec4f,
    route: vec4f,
    route_ahead: vec4f,
    shadow: vec4f,
    grid_minor: vec4f,
    grid_major: vec4f,
    gap: vec4f,
}

@group(0) @binding(0) var<uniform> scene: Scene;

override FLATTEN: bool = false;

const OUTSIDE = vec4f(0.0, 0.0, 2.0, 1.0);

fn faded(color: vec4f, depth: f32) -> vec4f {
    let amount = smoothstep(scene.fade_near, scene.fade_far, depth);
    return mix(color, scene.background, amount * 0.55);
}

struct LineVertex {
    @builtin(position) position: vec4f,
    @location(0) depth: f32,
    @location(1) along: f32,
    @location(2) @interpolate(flat) played_until: f32,
}

@vertex
fn line_vertex(
    @location(0) start: vec4f,
    @location(1) end: vec4f,
    @builtin(vertex_index) corner: u32,
    @builtin(instance_index) sample: u32,
) -> LineVertex {
    var out: LineVertex;
    out.position = OUTSIDE;
    if start.w < 0.5 {
        return out;
    }
    var a = start.xyz;
    var b = end.xyz;
    if FLATTEN {
        a.z = scene.floor_z;
        b.z = scene.floor_z;
    }
    var clip_a = scene.view_projection * vec4f(a, 1.0);
    var clip_b = scene.view_projection * vec4f(b, 1.0);
    if clip_a.z < 0.0 && clip_b.z < 0.0 {
        return out;
    }
    var from_share = 0.0;
    var to_share = 1.0;
    if clip_a.z < 0.0 {
        from_share = clip_a.z / (clip_a.z - clip_b.z);
        clip_a = mix(clip_a, clip_b, from_share);
    } else if clip_b.z < 0.0 {
        to_share = clip_a.z / (clip_a.z - clip_b.z);
        clip_b = mix(clip_a, clip_b, to_share);
    }

    let half_viewport = scene.viewport * 0.5;
    let screen_a = clip_a.xy / clip_a.w * half_viewport;
    let screen_b = clip_b.xy / clip_b.w * half_viewport;
    let delta = screen_b - screen_a;
    let span = length(delta);
    var direction = vec2f(1.0, 0.0);
    if span > 1e-4 {
        direction = delta / span;
    }
    let normal = vec2f(-direction.y, direction.x);
    let at_end = (corner & 1u) == 1u;
    let side = f32(corner >> 1u) * 2.0 - 1.0;
    let half_width = scene.line_width * 0.5;
    let along = select(-direction, direction, at_end) * half_width;
    let offset = (normal * side * half_width + along) / half_viewport;
    var clip = select(clip_a, clip_b, at_end);
    out.depth = clip.w;
    clip = vec4f(clip.xy + offset * clip.w, clip.zw);
    out.position = clip;
    out.along = select(from_share, to_share, at_end);
    out.played_until = -1.0;
    if sample < scene.played {
        out.played_until = 2.0;
    } else if sample == scene.played && scene.played_share > 0.0 {
        out.played_until = scene.played_share;
    }
    return out;
}

@fragment
fn line_fragment(in: LineVertex) -> @location(0) vec4f {
    if FLATTEN {
        return faded(scene.shadow, in.depth);
    }
    return faded(select(scene.route_ahead, scene.route, in.along < in.played_until), in.depth);
}

struct FloorVertex {
    @builtin(position) position: vec4f,
    @location(0) plane: vec2f,
    @location(1) depth: f32,
}

@vertex
fn floor_vertex(@builtin(vertex_index) corner: u32) -> FloorVertex {
    let share = vec2f(f32(corner & 1u), f32(corner >> 1u));
    let plane = mix(scene.grid_min, scene.grid_max, share);
    var out: FloorVertex;
    out.position = scene.view_projection * vec4f(plane, scene.floor_z, 1.0);
    out.plane = plane;
    out.depth = out.position.w;
    return out;
}

fn line_coverage(coordinate: vec2f, width: vec2f) -> f32 {
    let distance = abs(fract(coordinate - 0.5) - 0.5) / max(width, vec2f(1e-9));
    let density = 1.0 - smoothstep(vec2f(0.2), vec2f(0.6), width);
    let coverage = (1.0 - min(distance, vec2f(1.0))) * density;
    return max(coverage.x, coverage.y);
}

@fragment
fn floor_fragment(in: FloorVertex) -> @location(0) vec4f {
    let coordinate = (in.plane + scene.grid_phase) / scene.grid_step;
    let width = fwidth(coordinate);
    let edge_pixels = min(in.plane - scene.grid_min, scene.grid_max - in.plane) / max(fwidth(in.plane), vec2f(1e-9));
    let border = 1.0 - clamp(min(edge_pixels.x, edge_pixels.y) - 0.5, 0.0, 1.0);
    let minor = line_coverage(coordinate, width);
    let major = max(line_coverage(coordinate / 5.0, width / 5.0), border);
    let color = mix(scene.grid_minor, scene.grid_major, major);
    return vec4f(faded(color, in.depth).rgb, max(minor, major));
}

struct MarkerVertex {
    @builtin(position) position: vec4f,
    @location(0) local: vec2f,
    @location(1) @interpolate(flat) kind: u32,
}

@vertex
fn marker_vertex(
    @location(0) marker: vec4f,
    @builtin(vertex_index) corner: u32,
) -> MarkerVertex {
    let local = vec2f(f32(corner & 1u), f32(corner >> 1u)) * 2.0 - 1.0;
    var clip = scene.view_projection * vec4f(marker.xyz, 1.0);
    var out: MarkerVertex;
    out.kind = u32(marker.w);
    let radius = select(scene.marker_radius, scene.line_width * 1.25, out.kind == 2u);
    out.local = local * (radius + 1.0) / radius;
    let offset = local * (radius + 1.0) / (scene.viewport * 0.5);
    out.position = vec4f(clip.xy + offset * clip.w, clip.z, clip.w);
    if clip.z < 0.0 {
        out.position = OUTSIDE;
    }
    return out;
}

@fragment
fn marker_fragment(in: MarkerVertex) -> @location(0) vec4f {
    var distance = length(in.local);
    if in.kind == 1u {
        distance = (abs(in.local.x) + abs(in.local.y)) * 0.92;
    }
    let softness = fwidth(distance);
    let inside = 1.0 - smoothstep(1.0 - softness, 1.0, distance);
    if inside <= 0.0 {
        discard;
    }
    if in.kind == 2u {
        return vec4f(scene.route.rgb, inside);
    }
    let ring = smoothstep(0.62 - softness, 0.62, distance);
    return vec4f(mix(scene.background.rgb, scene.gap.rgb, ring), inside);
}
