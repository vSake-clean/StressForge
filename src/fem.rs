//! Analiza wytrzymałościowa MES na siatce wokselowej.
//!
//! * Model jest wokselizowany na wspólnej siatce (kostki o boku `h`).
//! * Każdy woksel to 8-węzłowy element sześcienny z modami niekompatybilnymi
//!   (Wilson–Taylor) – dobrze liczy zginanie już przy 2–3 wokselach grubości.
//! * Części sklejone dzielą węzły. Części „oparte” łączą sprężyny kontaktowe
//!   działające tylko na docisk (iteracja aktywnego zbioru), wkręty to wiązania.
//! * Mocowania to sprężyny do nieruchomego otoczenia (ściana/podłoga są
//!   niezniszczalne).
//! * Rozwiązanie: matrix-free CG z blokowym prekondycjonerem Jacobiego.
//! * Zadanie jest liniowe względem obciążenia użytkownika, więc liczymy stan od
//!   ciężaru własnego + stan od 1 N i szukamy mnożnika, przy którym naprężenie
//!   zredukowane (Hubera–Misesa) osiąga wytrzymałość materiału.

use crate::mesh::TriMesh;
use glam::Vec3;
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const G: f64 = 9.81;
const PEN: f64 = 3.0;
const GROUND: u32 = u32::MAX;
const MAX_VOXELS: usize = 90_000;

// ------------------------------------------------------------------ wejście

#[derive(Clone)]
pub struct PartIn {
    pub name: String,
    pub mesh: TriMesh,
    pub e: f64,        // MPa (efektywny)
    pub nu: f64,
    pub strength: f64, // MPa (efektywna)
    pub density: f64,  // kg/mm³ (efektywna)
    /// Normalna warstw wydruku i wytrzymałość między warstwami (ułamek `strength`).
    pub layer: Option<(Vec3, f64)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PairKind {
    Glue,
    Contact,
    Free,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SupportMode {
    Contact,
    Glue,
    Screws,
}

#[derive(Clone)]
pub struct ScrewIn {
    pub p: Vec3,
    pub dir: Vec3,
    pub radius: f32,
    pub length: f32,
}

#[derive(Clone)]
pub struct SupportIn {
    pub point: Vec3,
    /// Kierunek od modelu w stronę podpory (ściany/podłogi).
    pub normal: Vec3,
    pub mode: SupportMode,
    pub screws: Vec<(Vec3, f32)>,
    pub depth: f32,
    pub contact_rest: bool,
}

#[derive(Clone)]
pub struct LoadIn {
    pub point: Vec3,
    pub force: Vec3, // N
    pub radius: f32,
}

#[derive(Clone)]
pub struct SimInput {
    pub parts: Vec<PartIn>,
    pub pairs: Vec<(usize, usize, PairKind)>,
    pub screws: Vec<ScrewIn>,
    pub supports: Vec<SupportIn>,
    pub loads: Vec<LoadIn>,
    pub gravity: Option<Vec3>,
    pub cells_long: usize,
    /// Środki wokseli usuniętych przez wcześniejsze pęknięcia (symulacja po pęknięciu).
    pub removed: Vec<Vec3>,
}

#[derive(Default, Clone)]
pub struct Progress {
    pub stage: String,
    pub frac: f32,
}

// ------------------------------------------------------------------ wynik

pub struct VoxOut {
    pub ijk: [u32; 3],
    pub part: u16,
    pub nodes: [u32; 8],
}

pub struct SimResult {
    pub h: f32,
    pub origin: Vec3,
    pub dims: [usize; 3],
    pub cell: Vec<i32>,
    pub voxels: Vec<VoxOut>,
    pub node_pos: Vec<Vec3>,
    pub ug: Vec<Vec3>,
    pub uu: Vec<Vec3>,
    pub sg: Vec<[f32; 6]>,
    pub su: Vec<[f32; 6]>,
    pub strength: Vec<f32>,
    /// Warstwy wydruku dla każdej części: normalna i ułamek wytrzymałości między warstwami.
    pub layers: Vec<Option<(Vec3, f32)>>,
    pub ignored: Vec<bool>,
    /// Woksel dotyka mocowania (ściany/podłogi/wkrętu).
    pub supported: Vec<bool>,
    /// Suma obciążeń użytkownika [N] (dla mnożnika 1).
    pub user_load_n: f64,
    /// Obciążenie niszczące [N]; None = nie pęka w rozsądnym zakresie.
    pub fail_load_n: Option<f64>,
    pub self_weight_fail: bool,
    pub self_weight_util: f64,
    pub fail_voxel: Option<usize>,
    pub mass_kg: f64,
    /// Liczba obciążeń, które nie mają już w co działać (odpadły z kawałkiem modelu).
    pub loads_lost: usize,
    pub warnings: Vec<String>,
    pub info: String,
    pub size: f32,
}

impl SimResult {
    pub fn cell_idx(&self, i: i64, j: i64, k: i64) -> Option<usize> {
        let [nx, ny, nz] = self.dims;
        if i < 0 || j < 0 || k < 0 || i >= nx as i64 || j >= ny as i64 || k >= nz as i64 {
            return None;
        }
        let c = self.cell[i as usize + nx * (j as usize + ny * k as usize)];
        (c >= 0).then_some(c as usize)
    }

    /// Wytężenie (σ_red / R) w wokselu przy obciążeniu użytkownika `load_n`.
    pub fn util(&self, v: usize, load_n: f64) -> f64 {
        self.util_scaled(v, load_n, 1.0, 1.0, true)
    }

    /// Wytężenie przy przeskalowanym ciężarze własnym i wytrzymałości (inny materiał).
    /// Uwzględnia słabsze połączenie między warstwami wydruku (rozciąganie w poprzek warstw).
    pub fn util_scaled(&self, v: usize, load_n: f64, gscale: f64, rscale: f64, layers: bool) -> f64 {
        if self.ignored[v] {
            return 0.0;
        }
        let s = combine_scaled(&self.sg[v], gscale, &self.su[v], load_n);
        let r = self.strength[v] as f64 * rscale;
        let mut u = von_mises(&s) / r;
        if layers {
            if let Some((n, f)) = self.layers[self.voxels[v].part as usize] {
                u = u.max(normal_stress(&s, n) / (r * f as f64));
            }
        }
        u
    }

    /// Czy w wokselu decyduje rozwarstwienie (pęknięcie wzdłuż warstw wydruku).
    pub fn layer_governs(&self, v: usize, load_n: f64) -> Option<Vec3> {
        let (n, f) = self.layers[self.voxels[v].part as usize]?;
        let s = combine(&self.sg[v], &self.su[v], load_n);
        let r = self.strength[v] as f64;
        (normal_stress(&s, n) / (r * f as f64) > von_mises(&s) / r).then_some(n)
    }

    /// Obciążenie niszczące [N] po zmianie materiału: ciężar własny ×gscale, wytrzymałość ×rscale.
    pub fn fail_load_scaled(&self, gscale: f64, rscale: f64, layers: bool) -> Option<f64> {
        let max = |l: f64| (0..self.voxels.len()).map(|v| self.util_scaled(v, l, gscale, rscale, layers)).fold(0.0, f64::max);
        if max(0.0) >= 1.0 {
            return Some(0.0);
        }
        if self.user_load_n <= 0.0 {
            return None;
        }
        let mut hi = 1.0f64;
        while max(hi) < 1.0 {
            hi *= 2.0;
            if hi > 1e7 {
                return None;
            }
        }
        let mut lo = 0.0;
        for _ in 0..30 {
            let mid = 0.5 * (lo + hi);
            if max(mid) < 1.0 { lo = mid } else { hi = mid }
        }
        Some(hi)
    }

    pub fn max_util(&self, load_n: f64) -> (f64, usize) {
        let mut best = (0.0, 0);
        for v in 0..self.voxels.len() {
            let u = self.util(v, load_n);
            if u > best.0 {
                best = (u, v);
            }
        }
        best
    }

    pub fn displacement(&self, n: usize, load_n: f64) -> Vec3 {
        self.ug[n] + self.uu[n] * load_n as f32
    }

    /// Wyznacza pęknięcie przy obciążeniu niszczącym: płaszczyzna prostopadła do
    /// największego naprężenia głównego w najsłabszym miejscu, rozchodząca się przez
    /// cały przekrój; kawałki bez połączenia z mocowaniem odpadają.
    pub fn crack(&self) -> Option<Crack> {
        let fv = self.fail_voxel?;
        let ln = self.fail_load_n.unwrap_or(0.0);
        let s = combine(&self.sg[fv], &self.su[fv], ln);
        let mut normal = self.layer_governs(fv, ln).unwrap_or_else(|| principal_dir(&s));
        let a = normal.abs();
        if a.max_element() > 0.9 {
            normal = if a.x >= a.y && a.x >= a.z {
                Vec3::X
            } else if a.y >= a.z {
                Vec3::Y
            } else {
                Vec3::Z
            };
        }
        // grubość szczeliny tak, by warstwa wokseli była szczelna (rozdzielała bryłę)
        let half = 0.5 * self.h * (normal.x.abs() + normal.y.abs() + normal.z.abs()) + 1e-4 * self.h;
        let c0 = self.voxel_center(fv);
        let part = self.voxels[fv].part;
        let nv = self.voxels.len();
        let mut in_crack = vec![false; nv];
        let mut stack = vec![fv];
        in_crack[fv] = true;
        let mut slab = Vec::new();
        while let Some(v) = stack.pop() {
            slab.push(v);
            let [i, j, k] = self.voxels[v].ijk.map(|x| x as i64);
            for di in -1..=1 {
                for dj in -1..=1 {
                    for dk in -1..=1 {
                        if let Some(w) = self.cell_idx(i + di, j + dj, k + dk) {
                            if in_crack[w] || self.voxels[w].part != part {
                                continue;
                            }
                            let d = (self.voxel_center(w) - c0).dot(normal);
                            if d.abs() <= half {
                                in_crack[w] = true;
                                stack.push(w);
                            }
                        }
                    }
                }
            }
        }
        // składowe spójne po usunięciu szczeliny
        let mut comp = vec![u32::MAX; nv];
        let mut falling = vec![false; nv];
        let mut ncomp = 0;
        for start in 0..nv {
            if in_crack[start] || comp[start] != u32::MAX {
                continue;
            }
            let mut members = vec![];
            let mut st = vec![start];
            comp[start] = ncomp;
            let mut anchored = false;
            while let Some(v) = st.pop() {
                members.push(v);
                anchored |= self.supported[v] || self.ignored[v];
                let [i, j, k] = self.voxels[v].ijk.map(|x| x as i64);
                for (di, dj, dk) in [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)] {
                    if let Some(w) = self.cell_idx(i + di, j + dj, k + dk) {
                        if !in_crack[w] && comp[w] == u32::MAX {
                            comp[w] = ncomp;
                            st.push(w);
                        }
                    }
                }
            }
            if !anchored {
                for v in members {
                    falling[v] = true;
                }
            }
            ncomp += 1;
        }
        let pivot = slab.iter().map(|&v| self.voxel_center(v)).sum::<Vec3>() / slab.len() as f32;
        Some(Crack { normal, slab, in_crack, falling, pivot })
    }

    pub fn voxel_center(&self, v: usize) -> Vec3 {
        let [i, j, k] = self.voxels[v].ijk;
        self.origin + (Vec3::new(i as f32, j as f32, k as f32) + 0.5) * self.h
    }
}

pub struct Crack {
    pub normal: Vec3,
    pub slab: Vec<usize>,
    pub in_crack: Vec<bool>,
    pub falling: Vec<bool>,
    pub pivot: Vec3,
}

/// Kierunek największego naprężenia głównego (rozciągającego, a gdy go brak – największego co do modułu).
fn principal_dir(s: &[f64; 6]) -> Vec3 {
    let [xx, yy, zz, yz, xz, xy] = *s;
    let mut a = [[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]];
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0f64]];
    for _ in 0..30 {
        let (mut p, mut q, mut m) = (0, 1, 0.0);
        for i in 0..3 {
            for j in i + 1..3 {
                if a[i][j].abs() > m {
                    m = a[i][j].abs();
                    p = i;
                    q = j;
                }
            }
        }
        if m < 1e-12 {
            break;
        }
        let th = 0.5 * (2.0 * a[p][q]).atan2(a[q][q] - a[p][p]);
        let (c, sn) = (th.cos(), th.sin());
        for k in 0..3 {
            let (akp, akq) = (a[k][p], a[k][q]);
            a[k][p] = c * akp - sn * akq;
            a[k][q] = sn * akp + c * akq;
        }
        for k in 0..3 {
            let (apk, aqk) = (a[p][k], a[q][k]);
            a[p][k] = c * apk - sn * aqk;
            a[q][k] = sn * apk + c * aqk;
        }
        for k in 0..3 {
            let (vkp, vkq) = (v[k][p], v[k][q]);
            v[k][p] = c * vkp - sn * vkq;
            v[k][q] = sn * vkp + c * vkq;
        }
    }
    let lam = [a[0][0], a[1][1], a[2][2]];
    let mut best = 0;
    for i in 1..3 {
        if lam[i] > lam[best] {
            best = i;
        }
    }
    if lam[best] <= 0.0 {
        for i in 0..3 {
            if lam[i].abs() > lam[best].abs() {
                best = i;
            }
        }
    }
    Vec3::new(v[0][best] as f32, v[1][best] as f32, v[2][best] as f32).normalize_or_zero()
}

fn combine_scaled(a: &[f32; 6], ga: f64, b: &[f32; 6], s: f64) -> [f64; 6] {
    let mut o = [0.0; 6];
    for i in 0..6 {
        o[i] = a[i] as f64 * ga + b[i] as f64 * s;
    }
    o
}

/// Naprężenie normalne na płaszczyźnie o normalnej `n` (tensor w kolejności xx, yy, zz, yz, xz, xy).
fn normal_stress(s: &[f64; 6], n: Vec3) -> f64 {
    let [x, y, z] = [n.x as f64, n.y as f64, n.z as f64];
    x * x * s[0] + y * y * s[1] + z * z * s[2] + 2.0 * (y * z * s[3] + x * z * s[4] + x * y * s[5])
}

fn combine(a: &[f32; 6], b: &[f32; 6], s: f64) -> [f64; 6] {
    let mut r = [0.0; 6];
    for i in 0..6 {
        r[i] = a[i] as f64 + b[i] as f64 * s;
    }
    r
}

pub fn von_mises(s: &[f64; 6]) -> f64 {
    let [xx, yy, zz, yz, xz, xy] = *s;
    (0.5 * ((xx - yy).powi(2) + (yy - zz).powi(2) + (zz - xx).powi(2))
        + 3.0 * (yz * yz + xz * xz + xy * xy))
        .max(0.0)
        .sqrt()
}

// ------------------------------------------------------------------ element

fn dmat(e: f64, nu: f64) -> [[f64; 6]; 6] {
    let l = e * nu / ((1.0 + nu) * (1.0 - 2.0 * nu));
    let m = e / (2.0 * (1.0 + nu));
    let mut d = [[0.0; 6]; 6];
    for i in 0..3 {
        for j in 0..3 {
            d[i][j] = if i == j { l + 2.0 * m } else { l };
        }
        d[i + 3][i + 3] = m;
    }
    d
}

fn corner_sign(c: usize) -> [f64; 3] {
    [
        if c & 1 != 0 { 1.0 } else { -1.0 },
        if c & 2 != 0 { 1.0 } else { -1.0 },
        if c & 4 != 0 { 1.0 } else { -1.0 },
    ]
}

fn fill_b(b: &mut [[f64; 24]; 6], col: usize, g: [f64; 3]) {
    b[0][col] = g[0];
    b[1][col + 1] = g[1];
    b[2][col + 2] = g[2];
    b[3][col + 1] = g[2];
    b[3][col + 2] = g[1];
    b[4][col] = g[2];
    b[4][col + 2] = g[0];
    b[5][col] = g[1];
    b[5][col + 1] = g[0];
}

/// Macierz sztywności sześcianu o boku 1 i E = 1 (z kondensacją modów niekompatybilnych).
pub fn hex_k(nu: f64) -> Vec<f64> {
    let d = dmat(1.0, nu);
    let gp = 1.0 / 3f64.sqrt();
    let mut kuu = vec![[0.0f64; 24]; 24];
    let mut kua = vec![[0.0f64; 9]; 24];
    let mut kaa = [[0.0f64; 9]; 9];
    for g in 0..8 {
        let xi = corner_sign(g).map(|s| s * gp);
        let mut b = [[0.0; 24]; 6];
        for c in 0..8 {
            let s = corner_sign(c);
            let f = |a: usize| 1.0 + s[a] * xi[a];
            // dN/dx = 2 dN/dξ dla h = 1
            let grad = [
                2.0 * s[0] * f(1) * f(2) / 8.0,
                2.0 * s[1] * f(0) * f(2) / 8.0,
                2.0 * s[2] * f(0) * f(1) / 8.0,
            ];
            fill_b(&mut b, 3 * c, grad);
        }
        let mut ba = [[0.0; 24]; 6];
        for m in 0..3 {
            let mut grad = [0.0; 3];
            grad[m] = -4.0 * xi[m];
            fill_b(&mut ba, 3 * m, grad);
        }
        // DB i DBa
        let mut db = [[0.0; 24]; 6];
        let mut dba = [[0.0; 24]; 6];
        for i in 0..6 {
            for j in 0..24 {
                for k in 0..6 {
                    db[i][j] += d[i][k] * b[k][j];
                    if j < 9 {
                        dba[i][j] += d[i][k] * ba[k][j];
                    }
                }
            }
        }
        let w = 1.0 / 8.0; // det J
        for i in 0..24 {
            for j in 0..24 {
                let mut s = 0.0;
                for k in 0..6 {
                    s += b[k][i] * db[k][j];
                }
                kuu[i][j] += s * w;
            }
            for j in 0..9 {
                let mut s = 0.0;
                for k in 0..6 {
                    s += b[k][i] * dba[k][j];
                }
                kua[i][j] += s * w;
            }
        }
        for i in 0..9 {
            for j in 0..9 {
                let mut s = 0.0;
                for k in 0..6 {
                    s += ba[k][i] * dba[k][j];
                }
                kaa[i][j] += s * w;
            }
        }
    }
    let inv = invert9(kaa);
    let mut k = vec![0.0; 576];
    for i in 0..24 {
        for j in 0..24 {
            let mut s = 0.0;
            for a in 0..9 {
                for bb in 0..9 {
                    s += kua[i][a] * inv[a][bb] * kua[j][bb];
                }
            }
            k[i * 24 + j] = kuu[i][j] - s;
        }
    }
    k
}

fn invert9(mut a: [[f64; 9]; 9]) -> [[f64; 9]; 9] {
    let mut inv = [[0.0; 9]; 9];
    for i in 0..9 {
        inv[i][i] = 1.0;
    }
    for c in 0..9 {
        let mut p = c;
        for r in c + 1..9 {
            if a[r][c].abs() > a[p][c].abs() {
                p = r;
            }
        }
        a.swap(c, p);
        inv.swap(c, p);
        let d = a[c][c];
        for j in 0..9 {
            a[c][j] /= d;
            inv[c][j] /= d;
        }
        for r in 0..9 {
            if r != c {
                let f = a[r][c];
                if f != 0.0 {
                    for j in 0..9 {
                        a[r][j] -= f * a[c][j];
                        inv[r][j] -= f * inv[c][j];
                    }
                }
            }
        }
    }
    inv
}

fn invert3(m: &[f64; 9]) -> [f64; 9] {
    let [a, b, c, d, e, f, g, h, i] = *m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if det.abs() < 1e-30 {
        let mut r = [0.0; 9];
        for k in 0..3 {
            let v = m[k * 4];
            r[k * 4] = if v.abs() > 1e-30 { 1.0 / v } else { 0.0 };
        }
        return r;
    }
    let id = 1.0 / det;
    [
        (e * i - f * h) * id,
        (c * h - b * i) * id,
        (b * f - c * e) * id,
        (f * g - d * i) * id,
        (a * i - c * g) * id,
        (c * d - a * f) * id,
        (d * h - e * g) * id,
        (b * g - a * h) * id,
        (a * e - b * d) * id,
    ]
}

// ------------------------------------------------------------------ wokselizacja

pub fn voxelize(mesh: &TriMesh, origin: Vec3, h: f32, dims: [usize; 3], owner: &mut [i16], pid: i16) {
    let [nx, ny, nz] = dims;
    let mut cols: Vec<Vec<u32>> = vec![Vec::new(); nx * nz];
    let ex = h * 1.37e-3;
    let ez = h * 0.91e-3;
    let cx = |i: usize| origin.x + (i as f32 + 0.5) * h + ex;
    let cz = |k: usize| origin.z + (k as f32 + 0.5) * h + ez;
    for t in 0..mesh.tris.len() {
        let (a, b, c) = mesh.tri(t);
        let mn = a.min(b).min(c);
        let mx = a.max(b).max(c);
        // zakres kolumn poszerzony o 1 – promienie są lekko przesunięte, a ściany leżące dokładnie
        // na osi kolumny nie mogą z niej wypaść; o trafieniu decyduje i tak test barycentryczny
        let i0 = (((mn.x - origin.x) / h - 0.5).ceil() - 1.0).max(0.0) as usize;
        let i1 = (((mx.x - origin.x) / h - 0.5).floor() + 1.0).min(nx as f32 - 1.0);
        let k0 = (((mn.z - origin.z) / h - 0.5).ceil() - 1.0).max(0.0) as usize;
        let k1 = (((mx.z - origin.z) / h - 0.5).floor() + 1.0).min(nz as f32 - 1.0);
        if i1 < 0.0 || k1 < 0.0 {
            continue;
        }
        for k in k0..=k1 as usize {
            for i in i0..=i1 as usize {
                cols[i + nx * k].push(t as u32);
            }
        }
    }
    let mut cross: Vec<(f32, i32)> = Vec::new();
    for k in 0..nz {
        for i in 0..nx {
            let list = &cols[i + nx * k];
            if list.is_empty() {
                continue;
            }
            let (px, pz) = (cx(i), cz(k));
            cross.clear();
            for &t in list {
                let (a, b, c) = mesh.tri(t as usize);
                // barycentryczne w płaszczyźnie XZ
                let d = (b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z);
                if d.abs() < 1e-12 {
                    continue;
                }
                let w1 = ((px - a.x) * (c.z - a.z) - (c.x - a.x) * (pz - a.z)) / d;
                let w2 = ((b.x - a.x) * (pz - a.z) - (px - a.x) * (b.z - a.z)) / d;
                let w0 = 1.0 - w1 - w2;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let y = w0 * a.y + w1 * b.y + w2 * c.y;
                let ny_ = (b - a).cross(c - a).y;
                cross.push((y, if ny_ < 0.0 { 1 } else { -1 }));
            }
            if cross.is_empty() {
                continue;
            }
            cross.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut w = 0;
            let mut p = 0;
            for j in 0..ny {
                let yc = origin.y + (j as f32 + 0.5) * h + h * 1.13e-3;
                while p < cross.len() && cross[p].0 < yc {
                    w += cross[p].1;
                    p += 1;
                }
                if w != 0 {
                    let idx = i + nx * (j + ny * k);
                    if owner[idx] < 0 {
                        owner[idx] = pid;
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ układ

#[derive(Clone)]
struct Spring {
    a: u32,
    b: u32,
    n: [f64; 3],
    kn: f64,
    kt: f64,
    unilateral: bool,
    active: bool,
    flips: u8,
}

impl Spring {
    fn apply(&self, d: [f64; 3]) -> [f64; 3] {
        let dn = d[0] * self.n[0] + d[1] * self.n[1] + d[2] * self.n[2];
        let mut r = [0.0; 3];
        for i in 0..3 {
            r[i] = self.kt * d[i] + (self.kn - self.kt) * dn * self.n[i];
        }
        r
    }
    fn block(&self) -> [f64; 9] {
        let mut r = [0.0; 9];
        for i in 0..3 {
            for j in 0..3 {
                r[i * 3 + j] =
                    (self.kn - self.kt) * self.n[i] * self.n[j] + if i == j { self.kt } else { 0.0 };
            }
        }
        r
    }
}

struct System {
    n: usize,
    row_ptr: Vec<u32>,
    cols: Vec<u32>,
    vals: Vec<[f64; 9]>,
    diag: Vec<[f64; 9]>,
    spr_ptr: Vec<u32>,
    spr_idx: Vec<u32>,
}

impl System {
    fn apply(&self, springs: &[Spring], x: &[f64], y: &mut [f64]) {
        y.par_chunks_mut(3).enumerate().for_each(|(n, yn)| {
            let mut acc = [0.0f64; 3];
            for e in self.row_ptr[n] as usize..self.row_ptr[n + 1] as usize {
                let c = self.cols[e] as usize * 3;
                let b = &self.vals[e];
                let (x0, x1, x2) = (x[c], x[c + 1], x[c + 2]);
                acc[0] += b[0] * x0 + b[1] * x1 + b[2] * x2;
                acc[1] += b[3] * x0 + b[4] * x1 + b[5] * x2;
                acc[2] += b[6] * x0 + b[7] * x1 + b[8] * x2;
            }
            for e in self.spr_ptr[n] as usize..self.spr_ptr[n + 1] as usize {
                let s = &springs[self.spr_idx[e] as usize];
                if !s.active {
                    continue;
                }
                let o = if s.a as usize == n { s.b } else { s.a };
                let mut d = [x[3 * n], x[3 * n + 1], x[3 * n + 2]];
                if o != GROUND {
                    let o = o as usize * 3;
                    d[0] -= x[o];
                    d[1] -= x[o + 1];
                    d[2] -= x[o + 2];
                }
                let f = s.apply(d);
                acc[0] += f[0];
                acc[1] += f[1];
                acc[2] += f[2];
            }
            yn.copy_from_slice(&acc);
        });
    }

    fn precond(&self, springs: &[Spring]) -> Vec<[f64; 9]> {
        let mut d = self.diag.clone();
        for s in springs.iter().filter(|s| s.active) {
            let b = s.block();
            for node in [s.a, s.b] {
                if node != GROUND {
                    for i in 0..9 {
                        d[node as usize][i] += b[i];
                    }
                }
            }
        }
        d.par_iter().map(invert3).collect()
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.par_chunks(4096)
        .zip(b.par_chunks(4096))
        .map(|(x, y)| x.iter().zip(y).map(|(p, q)| p * q).sum::<f64>())
        .sum()
}

struct Ctx<'a> {
    progress: &'a Mutex<Progress>,
    cancel: &'a AtomicBool,
}

impl Ctx<'_> {
    fn set(&self, stage: &str, frac: f32) {
        let mut p = self.progress.lock().unwrap();
        p.stage = stage.to_string();
        p.frac = frac;
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

fn cg(
    sys: &System,
    springs: &[Spring],
    f: &[f64],
    x: &mut [f64],
    ctx: &Ctx,
    stage: &str,
    frac: (f32, f32),
    tol: f64,
    mg: &Multigrid,
) -> Result<(usize, f64), String> {
    let nd = f.len();
    let fnorm = dot(f, f).sqrt();
    if fnorm == 0.0 {
        x.fill(0.0);
        return Ok((0, 0.0));
    }
    let mut r = vec![0.0; nd];
    sys.apply(springs, x, &mut r);
    r.par_iter_mut().zip(f).for_each(|(r, f)| *r = f - *r);
    let prec = |r: &[f64], z: &mut [f64]| mg.precondition(sys, r, z);
    let mut z = vec![0.0; nd];
    prec(&r, &mut z);
    let mut p = z.clone();
    let mut rz = dot(&r, &z);
    let mut q = vec![0.0; nd];
    let max_it = 3000.min(nd * 2 + 100);
    let mut rel = 1.0;
    for it in 0..max_it {
        rel = dot(&r, &r).sqrt() / fnorm;
        if rel < tol {
            return Ok((it, rel));
        }
        if it % 2 == 0 {
            if std::env::var("SF_DEBUG").is_ok() && it % 20 == 0 {
                eprintln!("  {stage} it {it} rel {rel:e}");
            }
            if ctx.cancelled() {
                return Err("Przerwano".into());
            }
            let prog = (rel.log10() / tol.log10()).clamp(0.0, 1.0) as f32;
            ctx.set(
                &format!("{stage} (iteracja {it})"),
                frac.0 + (frac.1 - frac.0) * prog,
            );
        }
        sys.apply(springs, &p, &mut q);
        let pq = dot(&p, &q);
        if pq <= 0.0 || !pq.is_finite() {
            break;
        }
        let alpha = rz / pq;
        x.par_iter_mut().zip(&p).for_each(|(x, p)| *x += alpha * p);
        r.par_iter_mut().zip(&q).for_each(|(r, q)| *r -= alpha * q);
        prec(&r, &mut z);
        let rz2 = dot(&r, &z);
        let beta = rz2 / rz;
        rz = rz2;
        p.par_iter_mut().zip(&z).for_each(|(p, z)| *p = z + beta * *p);
    }
    Ok((max_it, rel))
}


// ------------------------------------------------------------------ multigrid

/// Interpolacja z siatki grubszej (krok 2h) na drobniejszą – dla każdego węzła do 8 rodziców.
struct Prolong {
    ptr: Vec<u32>,
    idx: Vec<u32>,
    w: Vec<f64>,
}

struct Level {
    n: usize,
    row_ptr: Vec<u32>,
    cols: Vec<u32>,
    vals: Vec<[f64; 9]>,
    dinv: Vec<[f64; 9]>,
}

impl Level {
    fn apply(&self, x: &[f64], y: &mut [f64]) {
        y.par_chunks_mut(3).enumerate().for_each(|(n, yn)| {
            let mut acc = [0.0f64; 3];
            for e in self.row_ptr[n] as usize..self.row_ptr[n + 1] as usize {
                let c = self.cols[e] as usize * 3;
                let b = &self.vals[e];
                let (x0, x1, x2) = (x[c], x[c + 1], x[c + 2]);
                acc[0] += b[0] * x0 + b[1] * x1 + b[2] * x2;
                acc[1] += b[3] * x0 + b[4] * x1 + b[5] * x2;
                acc[2] += b[6] * x0 + b[7] * x1 + b[8] * x2;
            }
            yn.copy_from_slice(&acc);
        });
    }
}

/// Geometryczny multigrid (V-cykl, wygładzanie blokowym Jacobim) jako prekondycjoner CG.
/// Hierarchia jest budowana raz – ze wszystkimi sprężynami aktywnymi – więc jest
/// stałym, symetrycznym operatorem dla wszystkich rozwiązań.
pub struct Multigrid {
    omega: Vec<f64>,
    springs: Vec<Spring>,
    fine_dinv: Vec<[f64; 9]>,
    prolong: Vec<Prolong>,
    levels: Vec<Level>,
    dense: Option<(usize, Vec<f64>)>,
}

const SMOOTH: usize = 2;

fn mul3(b: &[f64; 9], r: &[f64]) -> [f64; 3] {
    [
        b[0] * r[0] + b[1] * r[1] + b[2] * r[2],
        b[3] * r[0] + b[4] * r[1] + b[5] * r[2],
        b[6] * r[0] + b[7] * r[1] + b[8] * r[2],
    ]
}

fn build_prolong(coords: &[[u32; 3]], group: &[u32]) -> (Prolong, Vec<[u32; 3]>, Vec<u32>) {
    let mut map: HashMap<(u32, u32, u32, u32), u32> = HashMap::new();
    let mut ccoords = Vec::new();
    let mut cgroup = Vec::new();
    let mut ptr = vec![0u32];
    let mut idx = Vec::new();
    let mut w = Vec::new();
    for (i, c) in coords.iter().enumerate() {
        let opts = |v: u32| -> Vec<(u32, f64)> {
            if v % 2 == 0 {
                vec![(v / 2, 1.0)]
            } else {
                vec![(v / 2, 0.5), (v / 2 + 1, 0.5)]
            }
        };
        for &(x, wx) in &opts(c[0]) {
            for &(y, wy) in &opts(c[1]) {
                for &(z, wz) in &opts(c[2]) {
                    let key = (x, y, z, group[i]);
                    let id = *map.entry(key).or_insert_with(|| {
                        ccoords.push([x, y, z]);
                        cgroup.push(group[i]);
                        ccoords.len() as u32 - 1
                    });
                    idx.push(id);
                    w.push(wx * wy * wz);
                }
            }
        }
        ptr.push(idx.len() as u32);
    }
    (Prolong { ptr, idx, w }, ccoords, cgroup)
}

/// Iloczyn Galerkina Pᵀ A P; `row(i, f)` wywołuje f(j, blok) dla każdego niezerowego bloku wiersza i.
fn galerkin(nf: usize, nc: usize, p: &Prolong, row: &dyn Fn(usize, &mut dyn FnMut(usize, &[f64; 9]))) -> Level {
    let mut rows: Vec<Vec<(u32, [f64; 9])>> = vec![Vec::new(); nc];
    let mut tmp: Vec<(u32, [f64; 9])> = Vec::new();
    fn add(v: &mut Vec<(u32, [f64; 9])>, c: u32, b: &[f64; 9], w: f64) {
        if let Some(e) = v.iter_mut().find(|e| e.0 == c) {
            for k in 0..9 {
                e.1[k] += w * b[k];
            }
        } else {
            let mut nb = [0.0; 9];
            for k in 0..9 {
                nb[k] = w * b[k];
            }
            v.push((c, nb));
        }
    }
    for i in 0..nf {
        tmp.clear();
        row(i, &mut |j, b| {
            for e in p.ptr[j] as usize..p.ptr[j + 1] as usize {
                add(&mut tmp, p.idx[e], b, p.w[e]);
            }
        });
        for e in p.ptr[i] as usize..p.ptr[i + 1] as usize {
            let (ci, wi) = (p.idx[e] as usize, p.w[e]);
            for (cj, b) in &tmp {
                add(&mut rows[ci], *cj, b, wi);
            }
        }
    }
    let mut row_ptr = vec![0u32; nc + 1];
    let mut cols = Vec::new();
    let mut vals = Vec::new();
    let mut dinv = Vec::with_capacity(nc);
    for (i, mut r) in rows.into_iter().enumerate() {
        r.sort_by_key(|e| e.0);
        let d = r.iter().find(|e| e.0 as usize == i).map(|e| e.1).unwrap_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        dinv.push(invert3(&d));
        for (c, b) in r {
            cols.push(c);
            vals.push(b);
        }
        row_ptr[i + 1] = cols.len() as u32;
    }
    Level { n: nc, row_ptr, cols, vals, dinv }
}

fn cholesky(a: &mut [f64], n: usize) {
    for j in 0..n {
        let mut d = a[j * n + j];
        for k in 0..j {
            d -= a[j * n + k] * a[j * n + k];
        }
        let d = d.max(1e-12 * a[j * n + j].abs().max(1e-30)).sqrt();
        a[j * n + j] = d;
        for i in j + 1..n {
            let mut s = a[i * n + j];
            for k in 0..j {
                s -= a[i * n + k] * a[j * n + k];
            }
            a[i * n + j] = s / d;
        }
    }
}

fn cholesky_solve(l: &[f64], n: usize, b: &mut [f64]) {
    for i in 0..n {
        let mut s = b[i];
        for k in 0..i {
            s -= l[i * n + k] * b[k];
        }
        b[i] = s / l[i * n + i];
    }
    for i in (0..n).rev() {
        let mut s = b[i];
        for k in i + 1..n {
            s -= l[k * n + i] * b[k];
        }
        b[i] = s / l[i * n + i];
    }
}

impl Multigrid {
    fn build(sys: &System, springs: &[Spring], coords: Vec<[u32; 3]>, group: Vec<u32>) -> Multigrid {
        let springs: Vec<Spring> = springs.to_vec();
        let fine_dinv = sys.precond(&springs);
        let mut prolong = Vec::new();
        let mut levels: Vec<Level> = Vec::new();
        let (mut coords, mut group) = (coords, group);
        let mut n = sys.n;
        while n > 250 && levels.len() < 10 {
            let (p, cc, cg) = build_prolong(&coords, &group);
            let nc = cc.len();
            if nc as f64 > n as f64 * 0.8 {
                break;
            }
            let lvl = if levels.is_empty() {
                galerkin(n, nc, &p, &|i, f| {
                    for e in sys.row_ptr[i] as usize..sys.row_ptr[i + 1] as usize {
                        f(sys.cols[e] as usize, &sys.vals[e]);
                    }
                    for e in sys.spr_ptr[i] as usize..sys.spr_ptr[i + 1] as usize {
                        let s = &springs[sys.spr_idx[e] as usize];
                        let b = s.block();
                        f(i, &b);
                        let o = if s.a as usize == i { s.b } else { s.a };
                        if o != GROUND {
                            f(o as usize, &b.map(|x| -x));
                        }
                    }
                })
            } else {
                let l = levels.last().unwrap();
                galerkin(n, nc, &p, &|i, f| {
                    for e in l.row_ptr[i] as usize..l.row_ptr[i + 1] as usize {
                        f(l.cols[e] as usize, &l.vals[e]);
                    }
                })
            };
            prolong.push(p);
            levels.push(lvl);
            coords = cc;
            group = cg;
            n = nc;
        }
        // najgrubszy poziom: rozkład Cholesky'ego (jeśli mały)
        let dense = levels.last().filter(|l| l.n <= 600).map(|l| {
            let nd = l.n * 3;
            let mut a = vec![0.0; nd * nd];
            for i in 0..l.n {
                for e in l.row_ptr[i] as usize..l.row_ptr[i + 1] as usize {
                    let j = l.cols[e] as usize;
                    for r in 0..3 {
                        for c in 0..3 {
                            a[(3 * i + r) * nd + 3 * j + c] = l.vals[e][r * 3 + c];
                        }
                    }
                }
            }
            cholesky(&mut a, nd);
            (nd, a)
        });
        let mut mg = Multigrid { omega: Vec::new(), springs, fine_dinv, prolong, levels, dense };
        // krok tłumionego Jacobiego: ω = 1.3 / λ_max(D⁻¹A), λ_max z metody potęgowej
        for l in 0..=mg.levels.len() {
            let n = if l == 0 { sys.n } else { mg.levels[l - 1].n };
            let mut x: Vec<f64> = (0..n * 3).map(|i| ((i * 7919 % 1000) as f64 / 1000.0) - 0.5).collect();
            let mut y = vec![0.0; n * 3];
            let mut lam = 1.0;
            for _ in 0..15 {
                if l == 0 {
                    sys.apply(&mg.springs, &x, &mut y)
                } else {
                    mg.levels[l - 1].apply(&x, &mut y)
                }
                let dinv = if l == 0 { &mg.fine_dinv } else { &mg.levels[l - 1].dinv };
                for i in 0..n {
                    let v = mul3(&dinv[i], &y[3 * i..3 * i + 3]);
                    y[3 * i..3 * i + 3].copy_from_slice(&v);
                }
                let ny = dot(&y, &y).sqrt();
                let nx = dot(&x, &x).sqrt();
                lam = ny / nx.max(1e-300);
                for i in 0..y.len() {
                    x[i] = y[i] / ny.max(1e-300);
                }
            }
            mg.omega.push(1.3 / (lam * 1.05));
        }
        mg
    }

    fn smooth(omega: f64, dinv: &[[f64; 9]], b: &[f64], ax: &[f64], x: &mut [f64]) {
        x.par_chunks_mut(3).enumerate().for_each(|(n, xn)| {
            let r = [b[3 * n] - ax[3 * n], b[3 * n + 1] - ax[3 * n + 1], b[3 * n + 2] - ax[3 * n + 2]];
            let d = mul3(&dinv[n], &r);
            for k in 0..3 {
                xn[k] += omega * d[k];
            }
        });
    }

    /// V-cykl na poziomie `l` (0 = siatka pełna): x ≈ A⁻¹ b.
    fn vcycle(&self, sys: &System, l: usize, b: &[f64], x: &mut [f64]) {
        let last = self.levels.len();
        if l == last && l > 0 {
            if let Some((nd, ch)) = &self.dense {
                x.copy_from_slice(b);
                cholesky_solve(ch, *nd, x);
                return;
            }
        }
        let apply = |x: &[f64], y: &mut [f64]| {
            if l == 0 {
                sys.apply(&self.springs, x, y)
            } else {
                self.levels[l - 1].apply(x, y)
            }
        };
        let dinv = if l == 0 { &self.fine_dinv } else { &self.levels[l - 1].dinv };
        let nd = b.len();
        let mut ax = vec![0.0; nd];
        x.fill(0.0);
        let sweeps = if l == last { 20 } else { SMOOTH };
        for s in 0..sweeps {
            if s > 0 {
                apply(x, &mut ax);
            }
            Self::smooth(self.omega[l], dinv, b, &ax, x);
        }
        if l == last {
            return;
        }
        apply(x, &mut ax);
        let p = &self.prolong[l];
        let nc = self.levels[l].n;
        let mut rc = vec![0.0; nc * 3];
        for i in 0..nd / 3 {
            let r = [b[3 * i] - ax[3 * i], b[3 * i + 1] - ax[3 * i + 1], b[3 * i + 2] - ax[3 * i + 2]];
            for e in p.ptr[i] as usize..p.ptr[i + 1] as usize {
                let c = p.idx[e] as usize * 3;
                for k in 0..3 {
                    rc[c + k] += p.w[e] * r[k];
                }
            }
        }
        let mut xc = vec![0.0; nc * 3];
        self.vcycle(sys, l + 1, &rc, &mut xc);
        x.par_chunks_mut(3).enumerate().for_each(|(i, xn)| {
            for e in p.ptr[i] as usize..p.ptr[i + 1] as usize {
                let c = p.idx[e] as usize * 3;
                for k in 0..3 {
                    xn[k] += p.w[e] * xc[c + k];
                }
            }
        });
        for _ in 0..SMOOTH {
            apply(x, &mut ax);
            Self::smooth(self.omega[l], dinv, b, &ax, x);
        }
    }

    fn precondition(&self, sys: &System, r: &[f64], z: &mut [f64]) {
        self.vcycle(sys, 0, r, z);
    }
}

// ------------------------------------------------------------------ główna procedura

struct Uf(Vec<usize>);
impl Uf {
    fn new(n: usize) -> Self {
        Uf((0..n).collect())
    }
    fn find(&mut self, mut a: usize) -> usize {
        while self.0[a] != a {
            self.0[a] = self.0[self.0[a]];
            a = self.0[a];
        }
        a
    }
    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a] = b;
        }
    }
}

pub fn run(
    input: &SimInput,
    progress: Arc<Mutex<Progress>>,
    cancel: Arc<AtomicBool>,
) -> Result<SimResult, String> {
    let ctx = Ctx { progress: &progress, cancel: &cancel };
    let mut warnings = Vec::new();
    if input.parts.is_empty() {
        return Err("Brak części do analizy".into());
    }
    if input.supports.is_empty() {
        return Err("Dodaj mocowanie (np. „Leży na podłodze” albo „Przykręcony do ściany”)".into());
    }

    // ---- siatka
    ctx.set("Wokselizacja", 0.0);
    let mut mn = Vec3::splat(f32::INFINITY);
    let mut mx = Vec3::splat(f32::NEG_INFINITY);
    for p in &input.parts {
        let (a, b) = p.mesh.bbox();
        mn = mn.min(a);
        mx = mx.max(b);
    }
    let ext = mx - mn;
    let size = ext.max_element().max(1e-3);
    let mut h = size / input.cells_long.max(8) as f32;
    let (origin, dims, owner) = loop {
        let dims = [
            ((ext.x / h - 1e-3).ceil() as usize).max(1),
            ((ext.y / h - 1e-3).ceil() as usize).max(1),
            ((ext.z / h - 1e-3).ceil() as usize).max(1),
        ];
        let origin = mn - (Vec3::new(dims[0] as f32, dims[1] as f32, dims[2] as f32) * h - ext) * 0.5;
        let mut owner = vec![-1i16; dims[0] * dims[1] * dims[2]];
        for (pi, p) in input.parts.iter().enumerate() {
            voxelize(&p.mesh, origin, h, dims, &mut owner, pi as i16);
        }
        let count = owner.iter().filter(|&&o| o >= 0).count();
        if count > MAX_VOXELS {
            h *= (count as f32 / MAX_VOXELS as f32).cbrt() * 1.02;
            warnings.push(format!(
                "Model zbyt szczegółowy dla tej dokładności – zmniejszono rozdzielczość do {h:.2} mm"
            ));
            continue;
        }
        if count == 0 {
            return Err(
                "Nie udało się wypełnić modelu wokselami. Upewnij się, że siatka jest zamknięta (szczelna)."
                    .into(),
            );
        }
        break (origin, dims, owner);
    };
    let [nx, ny, nz] = dims;
    let mut owner = owner;
    for p in &input.removed {
        let c = ((*p - origin) / h).floor();
        if c.x >= 0.0 && c.y >= 0.0 && c.z >= 0.0 && (c.x as usize) < nx && (c.y as usize) < ny && (c.z as usize) < nz {
            owner[c.x as usize + nx * (c.y as usize + ny * c.z as usize)] = -1;
        }
    }
    if !input.removed.is_empty() && owner.iter().all(|&o| o < 0) {
        return Err("Z modelu nic nie zostało".into());
    }
    for (pi, p) in input.parts.iter().enumerate() {
        if !owner.iter().any(|&o| o == pi as i16) {
            warnings.push(format!(
                "Część „{}” jest za cienka lub nieszczelna – pominięta (zwiększ dokładność)",
                p.name
            ));
        }
    }

    // ---- grupy (sklejone części dzielą węzły)
    let np = input.parts.len();
    let mut kind = vec![vec![PairKind::Glue; np]; np];
    for &(a, b, k) in &input.pairs {
        kind[a][b] = k;
        kind[b][a] = k;
    }
    let mut uf = Uf::new(np);
    for a in 0..np {
        for b in a + 1..np {
            if kind[a][b] == PairKind::Glue {
                uf.union(a, b);
            }
        }
    }
    let group: Vec<usize> = (0..np).map(|p| uf.find(p)).collect();

    // ---- woksele i węzły
    let mut cell = vec![-1i32; owner.len()];
    let mut voxels: Vec<VoxOut> = Vec::new();
    let mut node_map: HashMap<u64, u32> = HashMap::new();
    let mut node_gn: Vec<(u64, usize)> = Vec::new();
    let gnode = |i: usize, j: usize, k: usize| (i + (nx + 1) * (j + (ny + 1) * k)) as u64;
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let idx = i + nx * (j + ny * k);
                let o = owner[idx];
                if o < 0 {
                    continue;
                }
                let g = group[o as usize];
                let mut nodes = [0u32; 8];
                for c in 0..8 {
                    let gn = gnode(i + (c & 1), j + ((c >> 1) & 1), k + ((c >> 2) & 1));
                    let key = (gn << 10) | g as u64;
                    let id = *node_map.entry(key).or_insert_with(|| {
                        node_gn.push((gn, g));
                        node_gn.len() as u32 - 1
                    });
                    nodes[c] = id;
                }
                cell[idx] = voxels.len() as i32;
                voxels.push(VoxOut { ijk: [i as u32, j as u32, k as u32], part: o as u16, nodes });
            }
        }
    }
    let nn = node_gn.len();
    let node_pos: Vec<Vec3> = node_gn
        .iter()
        .map(|&(gn, _)| {
            let gn = gn as usize;
            let i = gn % (nx + 1);
            let j = (gn / (nx + 1)) % (ny + 1);
            let k = gn / ((nx + 1) * (ny + 1));
            origin + Vec3::new(i as f32, j as f32, k as f32) * h
        })
        .collect();

    // węzeł -> woksele
    let mut nv_ptr = vec![0u32; nn + 1];
    for v in &voxels {
        for &n in &v.nodes {
            nv_ptr[n as usize + 1] += 1;
        }
    }
    for i in 0..nn {
        nv_ptr[i + 1] += nv_ptr[i];
    }
    let mut nv_idx = vec![0u32; nv_ptr[nn] as usize];
    {
        let mut fill = nv_ptr.clone();
        for (vi, v) in voxels.iter().enumerate() {
            for &n in &v.nodes {
                nv_idx[fill[n as usize] as usize] = vi as u32;
                fill[n as usize] += 1;
            }
        }
    }
    let node_part: Vec<usize> = (0..nn)
        .map(|n| voxels[nv_idx[nv_ptr[n] as usize] as usize].part as usize)
        .collect();
    let is_surface = |n: usize| nv_ptr[n + 1] - nv_ptr[n] < 8;

    // ---- składanie macierzy
    ctx.set("Budowa macierzy sztywności", 0.05);
    let mut kcache: HashMap<u64, Arc<Vec<f64>>> = HashMap::new();
    let part_k: Vec<Arc<Vec<f64>>> = input
        .parts
        .iter()
        .map(|p| kcache.entry(p.nu.to_bits()).or_insert_with(|| Arc::new(hex_k(p.nu))).clone())
        .collect();
    let mut row_ptr = vec![0u32; nn + 1];
    let mut cols: Vec<u32> = Vec::new();
    {
        let mut nb: Vec<u32> = Vec::with_capacity(27);
        for n in 0..nn {
            nb.clear();
            for e in nv_ptr[n]..nv_ptr[n + 1] {
                nb.extend_from_slice(&voxels[nv_idx[e as usize] as usize].nodes);
            }
            nb.sort_unstable();
            nb.dedup();
            cols.extend_from_slice(&nb);
            row_ptr[n + 1] = cols.len() as u32;
        }
    }
    let mut vals = vec![[0.0f64; 9]; cols.len()];
    for v in &voxels {
        let p = &input.parts[v.part as usize];
        let s = p.e * h as f64;
        let k = &part_k[v.part as usize];
        for a in 0..8 {
            let na = v.nodes[a] as usize;
            let row = &cols[row_ptr[na] as usize..row_ptr[na + 1] as usize];
            for b in 0..8 {
                let pos = row_ptr[na] as usize + row.binary_search(&v.nodes[b]).unwrap();
                let blk = &mut vals[pos];
                for i in 0..3 {
                    for j in 0..3 {
                        blk[i * 3 + j] += s * k[(3 * a + i) * 24 + 3 * b + j];
                    }
                }
            }
        }
    }
    let diag: Vec<[f64; 9]> = (0..nn)
        .map(|n| {
            let row = &cols[row_ptr[n] as usize..row_ptr[n + 1] as usize];
            vals[row_ptr[n] as usize + row.binary_search(&(n as u32)).unwrap()]
        })
        .collect();

    // ---- sprężyny: styki między częściami
    let mut springs: Vec<Spring> = Vec::new();
    let kref = |p: usize| input.parts[p].e * h as f64 * PEN;
    {
        let mut contact: HashMap<(u32, u32), (f64, [f64; 3])> = HashMap::new();
        let face_corners: [[usize; 4]; 3] = [[1, 3, 5, 7], [2, 3, 6, 7], [4, 5, 6, 7]];
        for v in &voxels {
            let [i, j, k] = v.ijk.map(|x| x as usize);
            for axis in 0..3 {
                let (ii, jj, kk) = match axis {
                    0 => (i + 1, j, k),
                    1 => (i, j + 1, k),
                    _ => (i, j, k + 1),
                };
                if ii >= nx || jj >= ny || kk >= nz {
                    continue;
                }
                let c2 = cell[ii + nx * (jj + ny * kk)];
                if c2 < 0 {
                    continue;
                }
                let w = &voxels[c2 as usize];
                let (pa, pb) = (v.part as usize, w.part as usize);
                if group[pa] == group[pb] || kind[pa][pb] != PairKind::Contact {
                    continue;
                }
                let mut nrm = [0.0; 3];
                nrm[axis] = 1.0;
                for &c in &face_corners[axis] {
                    let a = v.nodes[c];
                    let b = w.nodes[c ^ (1 << axis)];
                    let e = contact.entry((a, b)).or_insert((0.0, [0.0; 3]));
                    e.0 += 0.25 * kref(pa).min(kref(pb));
                    for d in 0..3 {
                        e.1[d] += nrm[d];
                    }
                }
            }
        }
        for ((a, b), (k, n)) in contact {
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            springs.push(Spring {
                a,
                b,
                n: n.map(|x| x / l),
                kn: k,
                kt: k,
                unilateral: true,
                active: true,
                flips: 0,
            });
        }
    }

    // ---- wkręty między częściami
    {
        let mut by_gn: HashMap<u64, Vec<u32>> = HashMap::new();
        for (id, &(gn, _)) in node_gn.iter().enumerate() {
            by_gn.entry(gn).or_default().push(id as u32);
        }
        for s in &input.screws {
            let dir = s.dir.normalize_or_zero();
            let mut bonded = 0;
            for list in by_gn.values() {
                if list.len() < 2 {
                    continue;
                }
                let p = node_pos[list[0] as usize] - s.p;
                let t = p.dot(dir);
                if t < -h || t > s.length + h {
                    continue;
                }
                if (p - dir * t).length() > s.radius.max(0.6 * h) {
                    continue;
                }
                for &o in &list[1..] {
                    let k = kref(node_part[list[0] as usize]) * 2.0;
                    springs.push(Spring {
                        a: list[0],
                        b: o,
                        n: [1.0, 0.0, 0.0],
                        kn: k,
                        kt: k,
                        unilateral: false,
                        active: true,
                        flips: 0,
                    });
                    bonded += 1;
                }
            }
            if bonded == 0 {
                warnings.push(
                    "Jeden z wkrętów między częściami nic nie łączy (nie przechodzi przez dwie części)".into(),
                );
            }
        }
    }

    // ---- mocowania (ściana / podłoga – niezniszczalne)
    let mut supported = vec![false; nn];
    for (si, s) in input.supports.iter().enumerate() {
        let n = s.normal.normalize_or_zero();
        let nf = [n.x as f64, n.y as f64, n.z as f64];
        let mut count = 0;
        for id in 0..nn {
            let x = node_pos[id];
            let d = (x - s.point).dot(n);
            let on_plane = d > -0.75 * h && is_surface(id);
            let k = kref(node_part[id]) * 0.5;
            let mut push = |kn: f64, kt: f64, unilateral: bool| {
                springs.push(Spring { a: id as u32, b: GROUND, n: nf, kn, kt, unilateral, active: true, flips: 0 });
            };
            match s.mode {
                SupportMode::Glue => {
                    if on_plane {
                        push(k * 2.0, k * 2.0, false);
                        supported[id] = true;
                        count += 1;
                    }
                }
                SupportMode::Contact => {
                    if on_plane {
                        push(k, k, true);
                        supported[id] = true;
                        count += 1;
                    }
                }
                SupportMode::Screws => {
                    let in_screw = d > -s.depth - 0.5 * h
                        && s.screws.iter().any(|&(sp, r)| {
                            let q = x - sp;
                            (q - n * q.dot(n)).length() <= r.max(0.6 * h)
                        });
                    if in_screw {
                        push(k * 4.0, k * 4.0, false);
                        supported[id] = true;
                        count += 1;
                    } else if on_plane && s.contact_rest {
                        push(k, k, true);
                        supported[id] = true;
                    }
                }
            }
        }
        if count == 0 {
            warnings.push(format!(
                "Mocowanie nr {} nie dotyka modelu – sprawdź położenie ściany / wkrętów",
                si + 1
            ));
        }
    }

    // ---- części niepodparte (spadłyby) – unieruchamiamy i pomijamy
    let mut ignored_node = vec![false; nn];
    {
        let mut uf = Uf::new(nn);
        for v in &voxels {
            for c in 1..8 {
                uf.union(v.nodes[0] as usize, v.nodes[c] as usize);
            }
        }
        for s in &springs {
            if s.b != GROUND {
                uf.union(s.a as usize, s.b as usize);
            }
        }
        let mut root_sup = HashMap::new();
        for n in 0..nn {
            if supported[n] {
                root_sup.insert(uf.find(n), true);
            }
        }
        let mut names = std::collections::BTreeSet::new();
        for n in 0..nn {
            if !root_sup.contains_key(&uf.find(n)) {
                ignored_node[n] = true;
                names.insert(input.parts[node_part[n]].name.clone());
                springs.push(Spring {
                    a: n as u32,
                    b: GROUND,
                    n: [1.0, 0.0, 0.0],
                    kn: kref(node_part[n]),
                    kt: kref(node_part[n]),
                    unilateral: false,
                    active: true,
                    flips: 0,
                });
            }
        }
        if root_sup.is_empty() {
            return Err("Żadna część nie jest zamocowana – mocowanie nie dotyka modelu".into());
        }
        for name in names {
            warnings.push(format!(
                "Część „{name}” nie jest z niczym połączona ani zamocowana – odpadłaby (pominięta w analizie)"
            ));
        }
    }

    // sprężyny wg węzłów
    let mut spr_ptr = vec![0u32; nn + 1];
    for s in &springs {
        spr_ptr[s.a as usize + 1] += 1;
        if s.b != GROUND {
            spr_ptr[s.b as usize + 1] += 1;
        }
    }
    for i in 0..nn {
        spr_ptr[i + 1] += spr_ptr[i];
    }
    let mut spr_idx = vec![0u32; spr_ptr[nn] as usize];
    {
        let mut fill = spr_ptr.clone();
        for (si, s) in springs.iter().enumerate() {
            for n in [s.a, s.b] {
                if n != GROUND {
                    spr_idx[fill[n as usize] as usize] = si as u32;
                    fill[n as usize] += 1;
                }
            }
        }
    }
    let sys = System { n: nn, row_ptr, cols, vals, diag, spr_ptr, spr_idx };
    ctx.set("Budowa multigridu", 0.08);
    let coords_group = {
        let coords: Vec<[u32; 3]> = node_gn
            .iter()
            .map(|&(gn, _)| {
                let gn = gn as usize;
                [(gn % (nx + 1)) as u32, ((gn / (nx + 1)) % (ny + 1)) as u32, (gn / ((nx + 1) * (ny + 1))) as u32]
            })
            .collect();
        let group: Vec<u32> = node_gn.iter().map(|&(_, g)| g as u32).collect();
        (coords, group)
    };
    let build_mg = |springs: &[Spring]| {
        let t = std::time::Instant::now();
        let mg = Multigrid::build(&sys, springs, coords_group.0.clone(), coords_group.1.clone());
        if std::env::var("SF_DEBUG").is_ok() {
            eprintln!(
                "MG: {:?}, omega {:?}, poziomy {:?}, dense {:?}",
                t.elapsed(),
                mg.omega,
                mg.levels.iter().map(|l| l.n).collect::<Vec<_>>(),
                mg.dense.as_ref().map(|d| d.0)
            );
        }
        mg
    };

    // ---- siły
    let nd = nn * 3;
    let mut fg = vec![0.0f64; nd];
    let mut mass = 0.0;
    let vol = (h as f64).powi(3);
    for v in &voxels {
        let m = input.parts[v.part as usize].density * vol;
        if !ignored_node[v.nodes[0] as usize] {
            mass += m;
        }
        if let Some(g) = input.gravity {
            let f = g.normalize_or_zero() * (m * G / 8.0) as f32;
            for &n in &v.nodes {
                fg[3 * n as usize] += f.x as f64;
                fg[3 * n as usize + 1] += f.y as f64;
                fg[3 * n as usize + 2] += f.z as f64;
            }
        }
    }
    let mut fl = vec![0.0f64; nd];
    let mut user_load = 0.0f64;
    let mut loads_lost = 0;
    for (li, l) in input.loads.iter().enumerate() {
        let mut ids: Vec<usize> = (0..nn)
            .filter(|&n| !ignored_node[n] && is_surface(n) && node_pos[n].distance(l.point) <= l.radius.max(0.75 * h))
            .collect();
        if ids.is_empty() {
            if let Some(best) = (0..nn)
                .filter(|&n| !ignored_node[n] && is_surface(n))
                .min_by(|&a, &b| node_pos[a].distance(l.point).total_cmp(&node_pos[b].distance(l.point)))
            {
                // po pęknięciu: obciążenie, pod którym nic nie zostało, odpadło razem z kawałkiem
                if !input.removed.is_empty() && node_pos[best].distance(l.point) > l.radius + 3.0 * h {
                    loads_lost += 1;
                    continue;
                }
                ids.push(best);
                if node_pos[best].distance(l.point) > 3.0 * h {
                    warnings.push(format!("Obciążenie nr {} jest daleko od modelu", li + 1));
                }
            }
        }
        let f = l.force / ids.len().max(1) as f32;
        for n in ids {
            fl[3 * n] += f.x as f64;
            fl[3 * n + 1] += f.y as f64;
            fl[3 * n + 2] += f.z as f64;
        }
        user_load += l.force.length() as f64;
    }

    // ---- rozwiązanie z kontaktem jednostronnym
    let ftot: Vec<f64> = fg.iter().zip(&fl).map(|(a, b)| a + b).collect();
    let mut ut = vec![0.0f64; nd];
    let mut total_it = 0;
    let mut its: Vec<usize> = Vec::new();
    let mut mg = build_mg(&springs);
    let n_uni = springs.iter().filter(|s| s.unilateral).count();
    let max_contact_it = if n_uni > 0 { 10 } else { 1 };
    let mut tol = if n_uni > 0 { 1e-2 } else { 1e-6 };
    for ci in 0..max_contact_it {
        let (it, _) = cg(
            &sys,
            &springs,
            &ftot,
            &mut ut,
            &ctx,
            &format!("Rozwiązywanie – ustalanie styków {}", ci + 1),
            (0.1 + 0.4 * ci as f32 / max_contact_it as f32, 0.1 + 0.4 * (ci + 1) as f32 / max_contact_it as f32),
            tol,
            &mg,
        )?;
        total_it += it;
        its.push(it);
        let mut changed = 0;
        let umax = ut.iter().fold(0.0f64, |a, b| a.max(b.abs()));
        let eps = umax * 1e-4;
        for s in springs.iter_mut().filter(|s| s.unilateral && s.flips < 3) {
            let ua = &ut[3 * s.a as usize..3 * s.a as usize + 3];
            let mut rel = [-ua[0], -ua[1], -ua[2]];
            if s.b != GROUND {
                let ub = &ut[3 * s.b as usize..3 * s.b as usize + 3];
                rel = [ub[0] - ua[0], ub[1] - ua[1], ub[2] - ua[2]];
            }
            let gap = rel[0] * s.n[0] + rel[1] * s.n[1] + rel[2] * s.n[2];
            // histereza: odrywa się dopiero przy wyraźnej szczelinie
            let should = if s.active { gap <= eps } else { gap < -eps };
            if should != s.active {
                s.active = should;
                s.flips += 1;
                changed += 1;
            }
        }
        if std::env::var("SF_DEBUG").is_ok() {
            eprintln!("kontakt: zmienionych {changed} z {n_uni}, aktywnych {}", springs.iter().filter(|s| s.unilateral && s.active).count());
        }
        if changed <= (n_uni / 100).max(2) {
            if tol <= 1e-6 {
                break;
            }
            tol = 1e-6;
        }
        if changed > 0 {
            mg = build_mg(&springs);
        }
    }
    if tol > 1e-6 {
        let (it, _) = cg(&sys, &springs, &ftot, &mut ut, &ctx, "Rozwiązywanie – dokładne", (0.5, 0.65), 1e-6, &mg)?;
        total_it += it;
        its.push(it);
    }

    // stabilność: czy coś się nie przewraca / nie odrywa
    let max_u = (0..nn)
        .filter(|&n| !ignored_node[n])
        .map(|n| Vec3::new(ut[3 * n] as f32, ut[3 * n + 1] as f32, ut[3 * n + 2] as f32).length())
        .fold(0.0f32, f32::max);
    let unstable = max_u > 0.15 * size || !max_u.is_finite();
    if unstable {
        warnings.push(
            "Model traci stabilność przy obciążeniu testowym (przewraca się / odrywa od podpory). \
             Dodaj mocowanie lub zmień kierunek obciążenia."
                .into(),
        );
    }

    // stan od 1 N (z ustalonym stanem kontaktu)
    let mut uu = vec![0.0f64; nd];
    if user_load > 0.0 {
        let fu: Vec<f64> = fl.iter().map(|f| f / user_load).collect();
        // dobry punkt startowy: rozwiązanie całkowite przeskalowane do 1 N
        uu.iter_mut().zip(&ut).for_each(|(u, t)| *u = t / user_load);
        let (it, _) = cg(&sys, &springs, &fu, &mut uu, &ctx, "Rozwiązywanie – stan jednostkowy", (0.7, 0.92), 1e-6, &mg)?;
        total_it += it;
        its.push(it);
    }
    let ug: Vec<f64> = (0..nd).map(|i| ut[i] - uu[i] * user_load).collect();

    // ---- naprężenia w środkach wokseli
    ctx.set("Naprężenia i ocena wytrzymałości", 0.95);
    let part_d: Vec<[[f64; 6]; 6]> = input.parts.iter().map(|p| dmat(p.e, p.nu)).collect();
    let stress_of = |u: &[f64], v: &VoxOut| -> [f32; 6] {
        let mut b = [[0.0; 24]; 6];
        for c in 0..8 {
            let s = corner_sign(c);
            fill_b(&mut b, 3 * c, [s[0] / (4.0 * h as f64), s[1] / (4.0 * h as f64), s[2] / (4.0 * h as f64)]);
        }
        let mut eps = [0.0; 6];
        for r in 0..6 {
            for c in 0..8 {
                let n = v.nodes[c] as usize * 3;
                for d in 0..3 {
                    eps[r] += b[r][3 * c + d] * u[n + d];
                }
            }
        }
        let dm = &part_d[v.part as usize];
        let mut s = [0.0f32; 6];
        for r in 0..6 {
            let mut acc = 0.0;
            for c in 0..6 {
                acc += dm[r][c] * eps[c];
            }
            s[r] = acc as f32;
        }
        s
    };
    let sg: Vec<[f32; 6]> = voxels.par_iter().map(|v| stress_of(&ug, v)).collect();
    let su: Vec<[f32; 6]> = voxels.par_iter().map(|v| stress_of(&uu, v)).collect();
    // Naprężenie w środku woksela leży pół woksela pod powierzchnią – ekstrapolujemy
    // liniowo do powierzchni (na podstawie sąsiada po przeciwnej stronie).
    let extrapolate = |src: &[[f32; 6]]| -> Vec<[f32; 6]> {
        (0..voxels.len())
            .into_par_iter()
            .map(|vi| {
                let v = &voxels[vi];
                let [i, j, k] = v.ijk.map(|x| x as i64);
                let same = |di: i64, dj: i64, dk: i64| -> Option<usize> {
                    let (a, b, c) = (i + di, j + dj, k + dk);
                    if a < 0 || b < 0 || c < 0 || a >= nx as i64 || b >= ny as i64 || c >= nz as i64 {
                        return None;
                    }
                    let w = cell[a as usize + nx * (b as usize + ny * c as usize)];
                    (w >= 0 && voxels[w as usize].part == v.part).then_some(w as usize)
                };
                let mut out = src[vi];
                for axis in 0..3 {
                    let mut d = [0i64; 3];
                    d[axis] = 1;
                    let plus = same(d[0], d[1], d[2]);
                    let minus = same(-d[0], -d[1], -d[2]);
                    let inner = match (plus, minus) {
                        (None, Some(m)) => m,
                        (Some(p), None) => p,
                        _ => continue,
                    };
                    for c in 0..6 {
                        out[c] += 0.5 * (src[vi][c] - src[inner][c]);
                    }
                }
                out
            })
            .collect()
    };
    let sg = extrapolate(&sg);
    let su = extrapolate(&su);
    let strength: Vec<f32> = voxels.iter().map(|v| input.parts[v.part as usize].strength as f32).collect();
    let layers = input.parts.iter().map(|p| p.layer.map(|(n, f)| (n.normalize_or_zero(), f as f32))).collect();
    let ignored: Vec<bool> = voxels.iter().map(|v| ignored_node[v.nodes[0] as usize]).collect();
    let supported_vox: Vec<bool> = voxels.iter().map(|v| v.nodes.iter().any(|&n| supported[n as usize])).collect();

    let to_v3 = |u: &[f64]| -> Vec<Vec3> {
        (0..nn).map(|n| Vec3::new(u[3 * n] as f32, u[3 * n + 1] as f32, u[3 * n + 2] as f32)).collect()
    };
    let mut res = SimResult {
        h,
        origin,
        dims,
        cell,
        voxels,
        node_pos,
        ug: to_v3(&ug),
        uu: to_v3(&uu),
        sg,
        su,
        strength,
        layers,
        ignored,
        supported: supported_vox,
        user_load_n: user_load,
        fail_load_n: None,
        self_weight_fail: false,
        self_weight_util: 0.0,
        fail_voxel: None,
        mass_kg: mass,
        loads_lost,
        warnings,
        info: String::new(),
        size,
    };

    // ---- szukanie obciążenia niszczącego
    let (u0, v0) = res.max_util(0.0);
    res.self_weight_util = u0;
    if u0 >= 1.0 {
        res.self_weight_fail = true;
        res.fail_load_n = Some(0.0);
        res.fail_voxel = Some(v0);
    } else if user_load > 0.0 {
        let mut hi = 1.0f64;
        while res.max_util(hi).0 < 1.0 && hi < 1e7 {
            hi *= 2.0;
        }
        if hi < 1e7 {
            let mut lo = 0.0;
            for _ in 0..50 {
                let mid = 0.5 * (lo + hi);
                if res.max_util(mid).0 < 1.0 {
                    lo = mid
                } else {
                    hi = mid
                }
            }
            res.fail_load_n = Some(hi);
            res.fail_voxel = Some(res.max_util(hi).1);
        }
    }
    res.info = format!(
        "{} wokseli ({:.2} mm), {} węzłów, {} poziomów MG, {} iteracji CG",
        res.voxels.len(),
        h,
        sys.n,
        mg.levels.len() + 1,
        total_it
    );
    if std::env::var("SF_DEBUG").is_ok() {
        eprintln!("iteracje CG: {its:?}");
    }
    ctx.set("Gotowe", 1.0);
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rigid_translation_has_no_force() {
        let k = hex_k(0.3);
        for i in 0..24 {
            let s: f64 = (0..8).map(|c| k[i * 24 + 3 * c]).sum();
            assert!(s.abs() < 1e-9, "row {i}: {s}");
        }
    }

    /// Wspornik 100×10×10 mm, PLA, utwierdzony klejem do ściany, 10 N na końcu.
    /// Analitycznie: ugięcie 1,14 mm, σ_max = 6 MPa.
    #[test]
    fn cantilever() {
        let mesh = TriMesh::cuboid_minmax(Vec3::ZERO, Vec3::new(100.0, 10.0, 10.0));
        let input = SimInput {
            parts: vec![PartIn {
                name: "belka".into(),
                mesh,
                e: 3500.0,
                nu: 0.3,
                strength: 50.0,
                density: 1.24e-6,
                layer: None,
            }],
            pairs: vec![],
            screws: vec![],
            supports: vec![SupportIn {
                point: Vec3::ZERO,
                normal: -Vec3::X,
                mode: SupportMode::Glue,
                screws: vec![],
                depth: 0.0,
                contact_rest: false,
            }],
            loads: vec![LoadIn { point: Vec3::new(100.0, 5.0, 5.0), force: Vec3::new(0.0, -10.0, 0.0), radius: 6.0 }],
            gravity: None,
            cells_long: 40,
            removed: vec![],
        };
        let r = run(&input, Default::default(), Default::default()).unwrap();
        let tip = (0..r.node_pos.len())
            .filter(|&n| r.node_pos[n].x > 95.0)
            .map(|n| r.displacement(n, 10.0).y)
            .fold(0.0f32, |a, b| a.min(b));
        let (u, _) = r.max_util(10.0);
        println!("tip {tip} mm, max sigma {} MPa, fail {:?} N, {}", u * 50.0, r.fail_load_n, r.info);
        assert!(tip < -0.9 && tip > -1.4, "ugięcie {tip}");
    }
}

#[cfg(test)]
mod hook_test {
    use super::*;

    /// Przykład z aplikacji: hak z PLA, 2 wkręty w ścianę, 5 kg na ramieniu.
    #[test]
    fn example_hook() {
        let t = std::time::Instant::now();
        let input = SimInput {
            parts: vec![PartIn {
                name: "hak".into(),
                mesh: TriMesh::example_hook(),
                e: 3500.0,
                nu: 0.36,
                strength: 50.0,
                density: 1.24e-6,
                layer: None,
            }],
            pairs: vec![],
            screws: vec![],
            supports: vec![SupportIn {
                point: Vec3::new(0.0, 40.0, 0.0),
                normal: -Vec3::Z,
                mode: SupportMode::Screws,
                screws: vec![(Vec3::new(0.0, 66.0, 6.0), 2.5), (Vec3::new(0.0, 10.0, 6.0), 2.5)],
                depth: 8.0,
                contact_rest: true,
            }],
            loads: vec![LoadIn { point: Vec3::new(0.0, 30.0, 36.0), force: Vec3::new(0.0, -5.0 * G as f32, 0.0), radius: 6.0 }],
            gravity: Some(-Vec3::Y),
            cells_long: 60,
            removed: vec![],
        };
        let r = run(&input, Default::default(), Default::default()).unwrap();
        let fv = r.fail_voxel.unwrap();
        let c = r.crack().unwrap();
        let nf = c.falling.iter().filter(|&&f| f).count();
        println!("pęknięcie: normalna {:?}, szczelina {} wokseli, odpada {} wokseli", c.normal, c.slab.len(), nf);
        assert!(nf > 500, "ramię powinno odpaść");
        println!(
            "czas {:?}: niszczące {:.1} kg, w {:?}, masa {:.1} g, {} {:?}",
            t.elapsed(),
            r.fail_load_n.unwrap() / G,
            r.voxel_center(fv),
            r.mass_kg * 1000.0,
            r.info,
            r.warnings
        );
        // dalej po pęknięciu: ramię z obciążeniem odpadło
        let mut next = input.clone();
        next.removed = (0..r.voxels.len()).filter(|&v| c.in_crack[v] || c.falling[v]).map(|v| r.voxel_center(v)).collect();
        let r2 = run(&next, Default::default(), Default::default()).unwrap();
        assert_eq!(r2.loads_lost, 1);
        assert!(r2.voxels.len() + next.removed.len() == r.voxels.len());
    }
}

#[cfg(test)]
mod stack_test {
    use super::*;

    fn part(name: &str, mn: Vec3, mx: Vec3) -> PartIn {
        PartIn { name: name.into(), mesh: TriMesh::cuboid_minmax(mn, mx), e: 3500.0, nu: 0.36, strength: 50.0, density: 1.24e-6, layer: None }
    }

    /// Dwie części położone na sobie, całość leży na podłodze, trzecia wisi w powietrzu.
    #[test]
    fn stacked_on_floor() {
        let input = SimInput {
            parts: vec![
                part("podstawa", Vec3::new(-30.0, 0.0, -10.0), Vec3::new(30.0, 10.0, 10.0)),
                part("klocek", Vec3::new(-10.0, 10.0, -10.0), Vec3::new(10.0, 30.0, 10.0)),
                part("lewitujący", Vec3::new(40.0, 20.0, -5.0), Vec3::new(50.0, 30.0, 5.0)),
            ],
            pairs: vec![(0, 1, PairKind::Contact)],
            screws: vec![],
            supports: vec![SupportIn {
                point: Vec3::ZERO,
                normal: -Vec3::Y,
                mode: SupportMode::Contact,
                screws: vec![],
                depth: 0.0,
                contact_rest: true,
            }],
            loads: vec![LoadIn { point: Vec3::new(0.0, 30.0, 0.0), force: Vec3::new(0.0, -100.0, 0.0), radius: 5.0 }],
            gravity: Some(-Vec3::Y),
            cells_long: 30,
            removed: vec![],
        };
        let r = run(&input, Default::default(), Default::default()).unwrap();
        println!("stos: {:?} N, {:?}, {}", r.fail_load_n, r.warnings, r.info);
        assert!(r.warnings.iter().any(|w| w.contains("lewitujący")));
        assert!(r.fail_load_n.map_or(true, |f| f > 1000.0));
    }
}

#[cfg(test)]
mod layer_test {
    use super::*;

    /// Hak drukowany na plecach (warstwy ⟂ Z): ramię rozciągane w poprzek warstw pęka wcześniej.
    #[test]
    fn layers_weaken_hook() {
        let mk = |layer| SimInput {
            parts: vec![PartIn { name: "hak".into(), mesh: TriMesh::example_hook(), e: 3500.0, nu: 0.36, strength: 50.0, density: 1.24e-6, layer }],
            pairs: vec![],
            screws: vec![],
            supports: vec![SupportIn {
                point: Vec3::new(0.0, 40.0, 0.0),
                normal: -Vec3::Z,
                mode: SupportMode::Screws,
                screws: vec![(Vec3::new(0.0, 66.0, 6.0), 4.0), (Vec3::new(0.0, 10.0, 6.0), 4.0)],
                depth: 8.0,
                contact_rest: true,
            }],
            loads: vec![LoadIn { point: Vec3::new(0.0, 30.0, 36.0), force: Vec3::new(0.0, -5.0 * G as f32, 0.0), radius: 6.0 }],
            gravity: Some(-Vec3::Y),
            cells_long: 36,
            removed: vec![],
        };
        let iso = run(&mk(None), Default::default(), Default::default()).unwrap();
        let lay = run(&mk(Some((Vec3::Z, 0.5))), Default::default(), Default::default()).unwrap();
        let (a, b) = (iso.fail_load_n.unwrap() / G, lay.fail_load_n.unwrap() / G);
        let c = lay.crack().unwrap();
        println!("izotropowo {a:.1} kg, z warstwami {b:.1} kg, normalna pęknięcia {:?}", c.normal);
        assert!(b < a * 0.95);
    }
}
