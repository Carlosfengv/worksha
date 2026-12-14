//! Read only a 3MF's embedded thumbnail or the triangles in a binary STL.
//! No external references, commands, desktop capture or temporary files.
use image::{Rgb, RgbImage};
use std::io::{Cursor, Read};

pub(super) fn thumbnail(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    if archive.len() > 1024 {
        return None;
    }
    let mut contents = Vec::new();
    for name in [
        "Metadata/thumbnail.png",
        "Metadata/plate_1.png",
        "Metadata/plate_no_light_1.png",
        "Metadata/thumbnail.jpg",
    ] {
        let Ok(file) = archive.by_name(name) else {
            continue;
        };
        if file.size() > 4 * 1024 * 1024 || !file.is_file() {
            continue;
        }
        let expected = file.size();
        file.take(expected + 1).read_to_end(&mut contents).ok()?;
        if contents.len() as u64 == expected {
            return Some(contents);
        }
        return None;
    }
    None
}

const W: usize = 960;
const H: usize = 640;
type Point = [f64; 3];

fn point(bytes: &[u8]) -> Option<Point> {
    let component = |i| f32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as f64;
    let (x, y, z) = (component(0), component(4), component(8));
    // Z-up, looking down on the front and right sides.
    let u = 0.8660254 * x + 0.5 * y;
    let v = 0.5 * x - 0.8660254 * y;
    let projected = [
        u,
        0.3826834 * v - 0.9238795 * z,
        0.9238795 * v + 0.3826834 * z,
    ];
    projected.iter().all(|n| n.is_finite()).then_some(projected)
}

/// Rasterize at a fixed resolution with depth testing. Bound triangle count
/// and covered rectangles independently to handle degenerate meshes cheaply.
pub(super) fn stl(bytes: &[u8]) -> Option<RgbImage> {
    let count = u32::from_le_bytes(bytes.get(80..84)?.try_into().ok()?) as usize;
    if !(1..=160_000).contains(&count) || bytes.len() != 84 + 50 * count {
        return None;
    }
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    let mut mesh = Vec::with_capacity(count);
    for raw in bytes[84..].chunks_exact(50) {
        let vertices = [
            point(&raw[12..24])?,
            point(&raw[24..36])?,
            point(&raw[36..48])?,
        ];
        for v in vertices {
            for axis in 0..2 {
                lo[axis] = lo[axis].min(v[axis]);
                hi[axis] = hi[axis].max(v[axis]);
            }
        }
        mesh.push(vertices);
    }
    let scale = 0.90 * (W as f64 / (hi[0] - lo[0])).min(H as f64 / (hi[1] - lo[1]));
    if !scale.is_finite() {
        return None;
    }
    let project = |[x, y, z]: Point| {
        [
            (x - (lo[0] + hi[0]) * 0.5) * scale + W as f64 * 0.5,
            (y - (lo[1] + hi[1]) * 0.5) * scale + H as f64 * 0.5,
            z * scale,
        ]
    };
    let mut out = RgbImage::from_pixel(W as u32, H as u32, Rgb([244, 246, 249]));
    let mut depth = vec![f64::NEG_INFINITY; W * H];
    let mut budget = 20_000_000usize;
    let mut visible = 0;
    for triangle in mesh {
        let [a, b, c] = triangle.map(project);
        let edge = |v: Point| [v[0] - a[0], v[1] - a[1], v[2] - a[2]];
        let [ux, uy, uz] = edge(b);
        let [vx, vy, vz] = edge(c);
        let area = ux * vy - uy * vx;
        if area.abs() < 1e-6 {
            continue;
        }
        let nx = uy * vz - uz * vy;
        let ny = uz * vx - ux * vz;
        let length = (nx * nx + ny * ny + area * area).sqrt();
        let light =
            ((-0.48 * nx - 0.75 * ny + 0.45 * area) * area.signum() / length).clamp(-0.3, 1.0);
        let shade = 0.66 + light * 0.34;
        let color = Rgb([171., 196., 219.].map(|v| (v * shade) as u8));
        let bounds = |i: usize, max: usize| {
            let min = a[i].min(b[i]).min(c[i]).floor() as usize;
            let end = a[i].max(b[i]).max(c[i]).ceil() as usize;
            min.min(max)..end.min(max)
        };
        let xs = bounds(0, W);
        let ys = bounds(1, H);
        budget = budget.checked_sub(xs.len() * ys.len())?;
        for y in ys {
            let dy = y as f64 + 0.5 - a[1];
            for x in xs.clone() {
                let dx = x as f64 + 0.5 - a[0];
                let u = (dx * vy - dy * vx) / area;
                let v = (ux * dy - uy * dx) / area;
                if u < 0.0 || v < 0.0 || u + v > 1.0 {
                    continue;
                }
                let z = a[2] + u * uz + v * vz;
                let old = &mut depth[y * W + x];
                if z > *old {
                    if !old.is_finite() {
                        visible += 1;
                    }
                    *old = z;
                    out.put_pixel(x as u32, y as u32, color);
                }
            }
        }
    }
    (visible > 256).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn binary_stl_uses_mesh_coordinates_not_the_header_or_an_external_file() {
        let mut bytes = vec![0u8; 80];
        bytes.extend(2u32.to_le_bytes());
        for face in [[0, 1, 2], [0, 2, 3]] {
            bytes.extend([0u8; 12]);
            for index in face {
                let p = [
                    [0f32, 0., 0.],
                    [180., 0., 0.],
                    [180., 0., 82.],
                    [0., 0., 82.],
                ][index];
                for x in p {
                    bytes.extend(x.to_le_bytes())
                }
            }
            bytes.extend([0u8; 2]);
        }
        let image = stl(&bytes).unwrap();
        assert_eq!(image.dimensions(), (960, 640));
        assert_ne!(image.get_pixel(480, 320), image.get_pixel(0, 0));
        assert!(stl(&bytes[..bytes.len() - 1]).is_none());
        bytes[96..100].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(stl(&bytes).is_none());
        bytes[80..84].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(stl(&bytes).is_none());
    }

    #[test]
    fn reads_only_standard_3mf_thumbnail_members() {
        for (path, expected) in [
            ("Metadata/thumbnail.png", true),
            ("Metadata/plate_1.png", true),
            ("../Metadata/thumbnail.png", false),
            ("Assets/input.png", false),
        ] {
            let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
            archive
                .start_file(path, zip::write::SimpleFileOptions::default())
                .unwrap();
            archive.write_all(b"embedded pixels").unwrap();
            let bytes = archive.finish().unwrap().into_inner();
            let actual = thumbnail(&bytes);
            assert_eq!(
                actual.as_deref(),
                expected.then_some(b"embedded pixels".as_slice())
            );
        }
        assert!(thumbnail(b"not an archive").is_none());
    }
}
