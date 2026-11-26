// SPDX-FileCopyrightText: 2026 Jean-Pierre De Jesus DIAZ <me@jeandudey.tech>
// SPDX-License-Identifier: GPL-3.0-or-later

//! A stylized head built in code, facing +z with +y up and a radius of about one unit.
//!
//! The skin is described by a signed distance function, a blend of simple shapes, which is turned
//! into triangles with surface nets. The eyes are separate spheres.

use glam::{Vec2, Vec3};

use crate::Vertex;

/// Size of the cells the skin is sampled with.
const CELL: f32 = 0.028;
const BOUNDS_MIN: Vec3 = Vec3::new(-1.1, -1.7, -1.2);
const BOUNDS_MAX: Vec3 = Vec3::new(1.1, 1.3, 1.35);

const SKIN: Vec3 = Vec3::new(0.66, 0.70, 0.76);
const HAIR: Vec3 = Vec3::new(0.20, 0.22, 0.27);
const BROW: Vec3 = Vec3::new(0.24, 0.26, 0.31);
const LIPS: Vec3 = Vec3::new(0.60, 0.50, 0.56);
const SCLERA: Vec3 = Vec3::new(0.90, 0.92, 0.94);
const IRIS: Vec3 = Vec3::new(0.20, 0.52, 0.72);
const PUPIL: Vec3 = Vec3::new(0.03, 0.03, 0.05);

/// Height where the neck is cut.
const NECK_BASE: f32 = -1.55;

const EYE_CENTER: Vec3 = Vec3::new(0.28, 0.03, 0.680);
const EYE_RADIUS: f32 = 0.132;

pub fn head() -> (Vec<Vertex>, Vec<u32>) {
    let (positions, mut indices) = surface_nets(skin_distance, BOUNDS_MIN, BOUNDS_MAX, CELL);

    let mut vertices = positions
        .into_iter()
        .map(|pos| Vertex {
            pos: pos.to_array(),
            normal: gradient(skin_distance, pos).to_array(),
            color: skin_color(pos).to_array(),
        })
        .collect::<Vec<_>>();

    for side in [-1.0, 1.0] {
        let center = EYE_CENTER * Vec3::new(side, 1.0, 1.0);
        eye(center, &mut vertices, &mut indices);
    }

    (vertices, indices)
}

/// Signed distance to the skin, negative inside the head.
fn skin_distance(p: Vec3) -> f32 {
    // Everything but the middle of the face is symmetric.
    let m = Vec3::new(p.x.abs(), p.y, p.z);

    let cranium = ellipsoid(p - Vec3::new(0.0, 0.20, -0.08), Vec3::new(0.80, 0.94, 0.96));
    let face = ellipsoid(p - Vec3::new(0.0, -0.24, 0.17), Vec3::new(0.63, 0.74, 0.66));
    let jaw = ellipsoid(p - Vec3::new(0.0, -0.58, 0.22), Vec3::new(0.50, 0.34, 0.56));
    let chin = ellipsoid(p - Vec3::new(0.0, -0.79, 0.58), Vec3::new(0.21, 0.15, 0.19));
    let mut d = smooth_union(cranium, face, 0.25);
    d = smooth_union(d, jaw, 0.20);
    d = smooth_union(d, chin, 0.16);

    let neck = cone(
        p,
        Vec3::new(0.0, -0.45, -0.14),
        Vec3::new(0.0, -1.50, -0.22),
        0.37,
        0.40,
    );
    d = smooth_union(d, neck, 0.16);

    let brow = cone(
        m,
        Vec3::new(0.06, 0.23, 0.78),
        Vec3::new(0.46, 0.22, 0.68),
        0.085,
        0.065,
    );
    d = smooth_union(d, brow, 0.12);

    // Eye sockets, and the lids around the eyes.
    let socket = ellipsoid(m - Vec3::new(0.29, 0.03, 0.88), Vec3::new(0.19, 0.13, 0.17));
    d = smooth_subtraction(d, socket, 0.08);
    let lids = ring(m - EYE_CENTER, Vec2::new(0.148, 0.078), 0.105, 0.034);
    d = smooth_union(d, lids, 0.05);

    let bridge = cone(
        p,
        Vec3::new(0.0, 0.10, 0.80),
        Vec3::new(0.0, -0.23, 1.005),
        0.050,
        0.088,
    );
    let nostril = ellipsoid(
        m - Vec3::new(0.085, -0.265, 0.900),
        Vec3::new(0.085, 0.065, 0.085),
    );
    d = smooth_union(d, smooth_union(bridge, nostril, 0.06), 0.09);

    let [upper_lip, lower_lip] = lips(p);
    d = smooth_union(d, upper_lip, 0.045);
    d = smooth_union(d, lower_lip, 0.045);

    let ear = ellipsoid(
        m - Vec3::new(0.80, -0.04, -0.08),
        Vec3::new(0.12, 0.27, 0.18),
    );
    let ear_hollow = ellipsoid(
        m - Vec3::new(0.93, -0.03, -0.04),
        Vec3::new(0.08, 0.17, 0.09),
    );
    d = smooth_union(d, smooth_subtraction(ear, ear_hollow, 0.04), 0.06);

    // Cut the neck with a rounded edge.
    -smooth_union(-d, p.y - NECK_BASE, 0.06)
}

fn lips(p: Vec3) -> [f32; 2] {
    // The lips follow the curve of the face.
    let q = p + Vec3::new(0.0, 0.0, 0.65 * p.x * p.x);
    [
        ellipsoid(
            q - Vec3::new(0.0, -0.485, 0.840),
            Vec3::new(0.200, 0.036, 0.075),
        ),
        ellipsoid(
            q - Vec3::new(0.0, -0.562, 0.822),
            Vec3::new(0.165, 0.044, 0.075),
        ),
    ]
}

fn skin_color(p: Vec3) -> Vec3 {
    let m = Vec3::new(p.x.abs(), p.y, p.z);

    let hair = {
        let around = m.x.atan2(p.z);
        let hairline = hairline(around);
        smoothstep(hairline - 0.025, hairline + 0.025, p.y)
    };

    let brow_y = 0.245 + 0.05 * (1.0 - ((m.x - 0.30) / 0.22).powi(2));
    let brow = if p.z > 0.55 && m.x > 0.09 && m.x < 0.49 {
        1.0 - smoothstep(0.022, 0.045, (p.y - brow_y).abs())
    } else {
        0.0
    };

    let [upper_lip, lower_lip] = lips(p);
    let lip = 1.0 - smoothstep(0.004, 0.022, upper_lip.min(lower_lip));

    SKIN.lerp(LIPS, lip).lerp(BROW, brow).lerp(HAIR, hair)
}

/// Height of the hairline in the direction `around`, in radians from the front of the head to the
/// back: high on the forehead, lower at the temples, over the ears and low on the nape, which helps
/// to tell the front from the back.
fn hairline(around: f32) -> f32 {
    const POINTS: [(f32, f32); 8] = [
        (0.0, 0.68),
        (0.50, 0.64),
        (0.95, 0.46),
        (1.40, 0.31),
        (1.90, 0.29),
        (2.25, -0.08),
        (2.65, -0.32),
        (std::f32::consts::PI, -0.38),
    ];

    POINTS
        .windows(2)
        .find(|pair| around <= pair[1].0)
        .map(|pair| {
            let [(a, from), (b, to)] = [pair[0], pair[1]];
            from + (to - from) * smoothstep(a, b, around)
        })
        .unwrap_or(POINTS[POINTS.len() - 1].1)
}

/// Adds an eyeball looking towards +z, with its iris and pupil.
fn eye(center: Vec3, vertices: &mut Vec<Vertex>, indices: &mut Vec<u32>) {
    const SEGMENTS: u32 = 32;
    // Angle from the front of the eye of each ring of vertices. Rings are doubled where the color
    // changes to get sharp edges.
    let rings = [
        (0.0, PUPIL),
        (0.09, PUPIL),
        (0.16, PUPIL),
        (0.16, IRIS),
        (0.28, IRIS),
        (0.39, IRIS),
        (0.39, SCLERA),
        (0.75, SCLERA),
        (1.10, SCLERA),
        (1.55, SCLERA),
        (2.20, SCLERA),
        (std::f32::consts::PI, SCLERA),
    ];

    let first = vertices.len() as u32;
    for (angle, color) in rings {
        for segment in 0..=SEGMENTS {
            let around = segment as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
            let normal = Vec3::new(
                angle.sin() * around.cos(),
                angle.sin() * around.sin(),
                angle.cos(),
            );
            vertices.push(Vertex {
                pos: (center + normal * EYE_RADIUS).to_array(),
                normal: normal.to_array(),
                color: color.to_array(),
            });
        }
    }

    let row = SEGMENTS + 1;
    for ring in 0..rings.len() as u32 - 1 {
        for segment in 0..SEGMENTS {
            let a = first + ring * row + segment;
            let b = a + row;
            indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
}

/// Distance to an ellipsoid at the origin, approximate away from its surface.
fn ellipsoid(p: Vec3, radii: Vec3) -> f32 {
    let k0 = (p / radii).length();
    let k1 = (p / (radii * radii)).length();
    if k1 > 0.0 {
        k0 * (k0 - 1.0) / k1
    } else {
        -radii.min_element()
    }
}

/// Distance to a capsule from `a` to `b` whose radius goes from `radius_a` to `radius_b`.
fn cone(p: Vec3, a: Vec3, b: Vec3, radius_a: f32, radius_b: f32) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0);
    (p - a - ab * t).length() - (radius_a + (radius_b - radius_a) * t)
}

/// Distance to an elliptic ring facing +z at depth `z`.
fn ring(p: Vec3, radii: Vec2, z: f32, thickness: f32) -> f32 {
    let q = Vec2::new(p.x, p.y);
    let k0 = (q / radii).length();
    let k1 = (q / (radii * radii)).length();
    let in_plane = if k1 > 0.0 {
        k0 * (k0 - 1.0) / k1
    } else {
        -radii.min_element()
    };
    Vec2::new(in_plane, p.z - z).length() - thickness
}

fn smooth_union(a: f32, b: f32, k: f32) -> f32 {
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b + (a - b) * h - k * h * (1.0 - h)
}

/// Removes `b` from `a`.
fn smooth_subtraction(a: f32, b: f32, k: f32) -> f32 {
    -smooth_union(-a, b, k)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Direction in which the distance grows the fastest, the normal of the surface.
fn gradient(distance: impl Fn(Vec3) -> f32, p: Vec3) -> Vec3 {
    const E: f32 = 0.002;
    Vec3::new(
        distance(p + Vec3::X * E) - distance(p - Vec3::X * E),
        distance(p + Vec3::Y * E) - distance(p - Vec3::Y * E),
        distance(p + Vec3::Z * E) - distance(p - Vec3::Z * E),
    )
    .normalize_or_zero()
}

/// Triangulates the surface where `distance` is zero: one vertex in every cell the surface goes
/// through, and a quad around every cell edge it crosses. The triangles are counter-clockwise seen
/// from outside.
fn surface_nets(
    distance: impl Fn(Vec3) -> f32,
    min: Vec3,
    max: Vec3,
    cell: f32,
) -> (Vec<Vec3>, Vec<u32>) {
    let cells = ((max - min) / cell).ceil().as_uvec3().to_array();
    let [nx, ny, nz] = cells.map(|n| n as usize);
    let corner =
        |x: usize, y: usize, z: usize| min + Vec3::new(x as f32, y as f32, z as f32) * cell;
    let sample_index = |x: usize, y: usize, z: usize| (z * (ny + 1) + y) * (nx + 1) + x;
    let cell_index = |x: usize, y: usize, z: usize| (z * ny + y) * nx + x;

    let mut samples = vec![0.0; (nx + 1) * (ny + 1) * (nz + 1)];
    for z in 0..=nz {
        for y in 0..=ny {
            for x in 0..=nx {
                samples[sample_index(x, y, z)] = distance(corner(x, y, z));
            }
        }
    }

    let mut positions = Vec::new();
    let mut cell_vertices = vec![u32::MAX; nx * ny * nz];
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                // Average of the points where the surface crosses the edges of the cell.
                let mut sum = Vec3::ZERO;
                let mut crossings = 0;
                for a in 0..8_usize {
                    for axis in [1, 2, 4] {
                        if a & axis != 0 {
                            continue;
                        }
                        let [pa, pb] = [a, a | axis]
                            .map(|c| (x + (c & 1), y + (c >> 1 & 1), z + (c >> 2 & 1)));
                        let da = samples[sample_index(pa.0, pa.1, pa.2)];
                        let db = samples[sample_index(pb.0, pb.1, pb.2)];
                        if (da < 0.0) != (db < 0.0) {
                            let a = corner(pa.0, pa.1, pa.2);
                            let b = corner(pb.0, pb.1, pb.2);
                            sum += a.lerp(b, da / (da - db));
                            crossings += 1;
                        }
                    }
                }

                if crossings > 0 {
                    cell_vertices[cell_index(x, y, z)] = positions.len() as u32;
                    positions.push(sum / crossings as f32);
                }
            }
        }
    }

    let mut indices = Vec::new();
    for z in 0..=nz {
        for y in 0..=ny {
            for x in 0..=nx {
                let start = [x, y, z];
                let start_inside = samples[sample_index(x, y, z)] < 0.0;

                for axis in 0..3 {
                    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                    // The edge needs a cell on each of its four sides.
                    let size = [nx, ny, nz];
                    if start[axis] >= size[axis]
                        || start[u] == 0
                        || start[u] >= size[u]
                        || start[v] == 0
                        || start[v] >= size[v]
                    {
                        continue;
                    }

                    let mut end = start;
                    end[axis] += 1;
                    if (samples[sample_index(end[0], end[1], end[2])] < 0.0) == start_inside {
                        continue;
                    }

                    // The four cells around the edge, counter-clockwise looking down the axis.
                    let quad = [(1, 1), (0, 1), (0, 0), (1, 0)].map(|(du, dv)| {
                        let mut c = start;
                        c[u] -= du;
                        c[v] -= dv;
                        cell_vertices[cell_index(c[0], c[1], c[2])]
                    });
                    let [a, b, c, d] = quad;
                    if start_inside {
                        indices.extend_from_slice(&[a, b, c, a, c, d]);
                    } else {
                        indices.extend_from_slice(&[a, c, b, a, d, c]);
                    }
                }
            }
        }
    }

    (positions, indices)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn sphere(p: Vec3) -> f32 {
        p.length() - 0.8
    }

    #[test]
    fn surface_nets_closes_a_sphere_with_outward_triangles() {
        let (positions, indices) = surface_nets(sphere, Vec3::splat(-1.0), Vec3::splat(1.0), 0.1);

        let mut edges = HashMap::new();
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| positions[triangle[i] as usize]);
            assert!((b - a).cross(c - a).dot(a + b + c) > 0.0);

            for i in 0..3 {
                *edges
                    .entry((triangle[i], triangle[(i + 1) % 3]))
                    .or_insert(0) += 1;
            }
        }

        // Closed and consistently oriented: every edge is used once in each direction.
        for (&(a, b), &count) in &edges {
            assert_eq!(count, 1);
            assert_eq!(edges.get(&(b, a)), Some(&1));
        }
        assert!(positions.iter().all(|&p| sphere(p).abs() < 0.02));
    }

    #[test]
    fn the_head_fits_in_its_bounds() {
        let (vertices, indices) = head();

        assert!(!vertices.is_empty());
        assert!(indices.iter().all(|&i| (i as usize) < vertices.len()));
        for vertex in &vertices {
            let pos = Vec3::from(vertex.pos);
            assert!(
                pos.cmpgt(BOUNDS_MIN + CELL).all() && pos.cmplt(BOUNDS_MAX - CELL).all(),
                "{pos}"
            );
        }
    }
}
