//! Siatki trójkątów: wczytywanie STL/OBJ, bryły podstawowe, przecięcia z promieniem.

use glam::{Mat4, Vec3};
use std::path::Path;

#[derive(Clone, Default)]
pub struct TriMesh {
    pub pos: Vec<Vec3>,
    pub tris: Vec<[u32; 3]>,
}

impl TriMesh {
    pub fn tri(&self, t: usize) -> (Vec3, Vec3, Vec3) {
        let [a, b, c] = self.tris[t];
        (self.pos[a as usize], self.pos[b as usize], self.pos[c as usize])
    }

    pub fn add_tri(&mut self, a: Vec3, b: Vec3, c: Vec3) {
        let i = self.pos.len() as u32;
        self.pos.extend_from_slice(&[a, b, c]);
        self.tris.push([i, i + 1, i + 2]);
    }

    /// Czworokąt zorientowany tak, by normalna wskazywała `outward`.
    pub fn add_quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, outward: Vec3) {
        let n = (b - a).cross(c - a);
        if n.dot(outward) >= 0.0 {
            self.add_tri(a, b, c);
            self.add_tri(a, c, d);
        } else {
            self.add_tri(a, c, b);
            self.add_tri(a, d, c);
        }
    }

    pub fn append(&mut self, o: &TriMesh) {
        let off = self.pos.len() as u32;
        self.pos.extend_from_slice(&o.pos);
        self.tris
            .extend(o.tris.iter().map(|t| [t[0] + off, t[1] + off, t[2] + off]));
    }

    pub fn bbox(&self) -> (Vec3, Vec3) {
        let mut mn = Vec3::splat(f32::INFINITY);
        let mut mx = Vec3::splat(f32::NEG_INFINITY);
        for p in &self.pos {
            mn = mn.min(*p);
            mx = mx.max(*p);
        }
        if self.pos.is_empty() {
            (Vec3::ZERO, Vec3::ZERO)
        } else {
            (mn, mx)
        }
    }

    pub fn transformed(&self, m: &Mat4) -> TriMesh {
        TriMesh {
            pos: self.pos.iter().map(|p| m.transform_point3(*p)).collect(),
            tris: self.tris.clone(),
        }
    }

    /// Przesuwa siatkę tak, by środek prostopadłościanu otaczającego był w (0,0,0).
    pub fn centered(mut self) -> TriMesh {
        let (mn, mx) = self.bbox();
        let c = (mn + mx) * 0.5;
        for p in &mut self.pos {
            *p -= c;
        }
        self
    }

    /// Najbliższe przecięcie promienia; zwraca (t, normalna zwrócona w stronę promienia).
    pub fn ray_hit(&self, o: Vec3, d: Vec3) -> Option<(f32, Vec3)> {
        let mut best: Option<(f32, Vec3)> = None;
        for t in 0..self.tris.len() {
            let (a, b, c) = self.tri(t);
            if let Some(tt) = ray_tri(o, d, a, b, c) {
                if best.map_or(true, |(bt, _)| tt < bt) {
                    let mut n = (b - a).cross(c - a).normalize_or_zero();
                    if n.dot(d) > 0.0 {
                        n = -n;
                    }
                    best = Some((tt, n));
                }
            }
        }
        best
    }

    // ---------------------------------------------------------------- bryły

    pub fn cuboid(size: Vec3) -> TriMesh {
        let h = size * 0.5;
        Self::cuboid_minmax(-h, h)
    }

    pub fn cuboid_minmax(mn: Vec3, mx: Vec3) -> TriMesh {
        let mut m = TriMesh::default();
        let p = |x: bool, y: bool, z: bool| {
            Vec3::new(
                if x { mx.x } else { mn.x },
                if y { mx.y } else { mn.y },
                if z { mx.z } else { mn.z },
            )
        };
        let (f, t) = (false, true);
        m.add_quad(p(t, f, f), p(t, t, f), p(t, t, t), p(t, f, t), Vec3::X);
        m.add_quad(p(f, f, f), p(f, f, t), p(f, t, t), p(f, t, f), -Vec3::X);
        m.add_quad(p(f, t, f), p(f, t, t), p(t, t, t), p(t, t, f), Vec3::Y);
        m.add_quad(p(f, f, f), p(t, f, f), p(t, f, t), p(f, f, t), -Vec3::Y);
        m.add_quad(p(f, f, t), p(t, f, t), p(t, t, t), p(f, t, t), Vec3::Z);
        m.add_quad(p(f, f, f), p(f, t, f), p(t, t, f), p(t, f, f), -Vec3::Z);
        m
    }

    /// Walec o osi Y, wyśrodkowany.
    pub fn cylinder(r: f32, h: f32, segs: usize) -> TriMesh {
        let mut m = TriMesh::default();
        let y0 = -h * 0.5;
        let y1 = h * 0.5;
        let pt = |i: usize, y: f32| {
            let a = i as f32 / segs as f32 * std::f32::consts::TAU;
            Vec3::new(r * a.cos(), y, r * a.sin())
        };
        for i in 0..segs {
            let j = (i + 1) % segs;
            let mid = (pt(i, 0.0) + pt(j, 0.0)) * 0.5;
            m.add_quad(pt(i, y0), pt(j, y0), pt(j, y1), pt(i, y1), mid);
            let (a, b) = (pt(i, y1), pt(j, y1));
            let c = Vec3::new(0.0, y1, 0.0);
            if (b - a).cross(c - a).y > 0.0 {
                m.add_tri(a, b, c)
            } else {
                m.add_tri(a, c, b)
            }
            let (a, b) = (pt(i, y0), pt(j, y0));
            let c = Vec3::new(0.0, y0, 0.0);
            if (b - a).cross(c - a).y < 0.0 {
                m.add_tri(a, b, c)
            } else {
                m.add_tri(a, c, b)
            }
        }
        m
    }

    /// Przykładowy hak ścienny: płytka montażowa (tył przy z=0) + ramię + zaczep.
    pub fn example_hook() -> TriMesh {
        let mut m = TriMesh::cuboid_minmax(Vec3::new(-25.0, 0.0, 0.0), Vec3::new(25.0, 80.0, 6.0));
        m.append(&TriMesh::cuboid_minmax(
            Vec3::new(-8.0, 20.0, 5.0),
            Vec3::new(8.0, 30.0, 50.0),
        ));
        m.append(&TriMesh::cuboid_minmax(
            Vec3::new(-8.0, 29.0, 43.0),
            Vec3::new(8.0, 42.0, 50.0),
        ));
        m
    }

    // ---------------------------------------------------------------- pliki

    pub fn load(path: &Path) -> Result<TriMesh, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("Nie można odczytać pliku: {e}"))?;
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let m = match ext.as_str() {
            "stl" => parse_stl(&bytes)?,
            "obj" => parse_obj(&String::from_utf8_lossy(&bytes))?,
            _ => return Err("Obsługiwane formaty: STL, OBJ".into()),
        };
        if m.tris.is_empty() {
            return Err("Plik nie zawiera trójkątów".into());
        }
        Ok(m)
    }

    /// Zapisuje siatkę jako binarny STL.
    pub fn save_stl(&self, path: &Path) -> Result<(), String> {
        let mut out = Vec::with_capacity(84 + self.tris.len() * 50);
        let mut head = [0u8; 80];
        let tag = b"StressForge";
        head[..tag.len()].copy_from_slice(tag);
        out.extend_from_slice(&head);
        out.extend_from_slice(&(self.tris.len() as u32).to_le_bytes());
        for t in 0..self.tris.len() {
            let (a, b, c) = self.tri(t);
            let n = (b - a).cross(c - a).normalize_or_zero();
            for v in [n, a, b, c] {
                for x in v.to_array() {
                    out.extend_from_slice(&x.to_le_bytes());
                }
            }
            out.extend_from_slice(&[0, 0]);
        }
        std::fs::write(path, out).map_err(|e| format!("Nie można zapisać pliku: {e}"))
    }
}

pub fn ray_tri(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let e1 = b - a;
    let e2 = c - a;
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > 1e-6).then_some(t)
}

fn parse_stl(b: &[u8]) -> Result<TriMesh, String> {
    if b.len() >= 84 {
        let n = u32::from_le_bytes([b[80], b[81], b[82], b[83]]) as usize;
        if 84 + n * 50 == b.len() {
            let mut m = TriMesh::default();
            let f = |o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
            for i in 0..n {
                let o = 84 + i * 50 + 12;
                let v = |k: usize| Vec3::new(f(o + k * 12), f(o + k * 12 + 4), f(o + k * 12 + 8));
                m.add_tri(v(0), v(1), v(2));
            }
            return Ok(m);
        }
    }
    let text = String::from_utf8_lossy(b);
    let mut m = TriMesh::default();
    let mut verts = Vec::with_capacity(3);
    for line in text.lines() {
        let mut it = line.split_whitespace();
        if it.next() == Some("vertex") {
            let c: Vec<f32> = it.filter_map(|s| s.parse().ok()).collect();
            if c.len() == 3 {
                verts.push(Vec3::new(c[0], c[1], c[2]));
            }
            if verts.len() == 3 {
                m.add_tri(verts[0], verts[1], verts[2]);
                verts.clear();
            }
        }
    }
    if m.tris.is_empty() {
        return Err("Nieprawidłowy plik STL".into());
    }
    Ok(m)
}

fn parse_obj(text: &str) -> Result<TriMesh, String> {
    let mut v = Vec::new();
    let mut m = TriMesh::default();
    for line in text.lines() {
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => {
                let c: Vec<f32> = it.take(3).filter_map(|s| s.parse().ok()).collect();
                if c.len() == 3 {
                    v.push(Vec3::new(c[0], c[1], c[2]));
                }
            }
            Some("f") => {
                let idx: Vec<usize> = it
                    .filter_map(|s| s.split('/').next()?.parse::<i64>().ok())
                    .filter_map(|i| {
                        let r = if i < 0 { v.len() as i64 + i } else { i - 1 };
                        (r >= 0 && (r as usize) < v.len()).then_some(r as usize)
                    })
                    .collect();
                for k in 1..idx.len().saturating_sub(1) {
                    m.add_tri(v[idx[0]], v[idx[k]], v[idx[k + 1]]);
                }
            }
            _ => {}
        }
    }
    if m.tris.is_empty() {
        return Err("Nieprawidłowy plik OBJ".into());
    }
    Ok(m)
}
