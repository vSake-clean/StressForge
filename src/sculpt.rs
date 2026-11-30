//! Zmiana kształtu modelu na podstawie wyników: dokładanie filamentu tam, gdzie pęka,
//! odchudzanie tam, gdzie materiał prawie nie pracuje, oraz gładkie siatki z wokseli.

use crate::fem::{self, SimInput, SimResult};
use crate::mesh::TriMesh;
use glam::Vec3;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const DIRS: [[i64; 3]; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

fn add(c: [i64; 3], d: [i64; 3]) -> [i64; 3] {
    [c[0] + d[0], c[1] + d[1], c[2] + d[2]]
}

/// Strefy, których nie wolno zmieniać: za ścianą/podłogą, otwory na wkręty, miejsca obciążeń.
#[derive(Default, Clone)]
pub struct Keepout {
    pub planes: Vec<(Vec3, Vec3)>,
    pub tubes: Vec<(Vec3, Vec3, f32)>,
    pub balls: Vec<(Vec3, f32)>,
}

impl Keepout {
    /// Punkt leży w otworze na wkręt albo przy obciążeniu.
    fn guarded(&self, x: Vec3) -> bool {
        self.tubes.iter().any(|(p, a, rr)| {
            let q = x - *p;
            (q - *a * q.dot(*a)).length() <= *rr
        }) || self.balls.iter().any(|(p, rr)| x.distance(*p) <= *rr)
    }
}

// ------------------------------------------------------------------ wzmacnianie

/// Bryły filamentu (w układzie świata) dla każdej części: warstwa o grubości `thickness`
/// dookoła przeciążonej powierzchni (wytężenie ≥ 60 % maksimum przy obciążeniu niszczącym).
/// Zwraca też liczbę dodanych wokseli.
pub fn reinforcement(r: &SimResult, keep: &Keepout, thickness: f32, smooth: bool) -> (HashMap<u16, TriMesh>, usize) {
    let Some(ln) = r.fail_load_n else { return (HashMap::new(), 0) };
    let h = r.h;
    let thr = r.max_util(ln).0 * 0.6;
    let center = |c: [i64; 3]| r.origin + (Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32) + 0.5) * h;
    let free = |c: [i64; 3]| {
        if r.cell_idx(c[0], c[1], c[2]).is_some() {
            return false;
        }
        let x = center(c);
        keep.planes.iter().all(|(p, n)| (x - *p).dot(*n) + 0.5 * h * (n.x.abs() + n.y.abs() + n.z.abs()) <= 1e-3 * h)
            && !keep.guarded(x)
    };
    let mut added: HashMap<[i64; 3], u16> = HashMap::new();
    let mut front = Vec::new();
    for (v, vx) in r.voxels.iter().enumerate() {
        if r.ignored[v] || r.util(v, ln) < thr {
            continue;
        }
        let c = vx.ijk.map(|x| x as i64);
        for d in DIRS {
            let n = add(c, d);
            if !added.contains_key(&n) && free(n) {
                added.insert(n, vx.part);
                front.push(n);
            }
        }
    }
    let layers = (thickness / h).round().max(1.0) as usize;
    for _ in 1..layers {
        let mut next = Vec::new();
        for c in &front {
            let part = added[c];
            for d in DIRS {
                let n = add(*c, d);
                if !added.contains_key(&n) && free(n) {
                    added.insert(n, part);
                    next.push(n);
                }
            }
        }
        front = next;
    }
    if added.is_empty() {
        return (HashMap::new(), 0);
    }
    // bryła wzmocnienia na siatce o połowę drobniejszej: nowe woksele + pół sąsiedniego woksela
    // modelu (zachodzi na model, ale jego ściany chowają się wewnątrz i nie migoczą)
    let mut per_part: HashMap<u16, HashSet<[i64; 3]>> = HashMap::new();
    for (c, &part) in &added {
        let set = per_part.entry(part).or_default();
        for s in 0..8 {
            set.insert([2 * c[0] + (s & 1), 2 * c[1] + ((s >> 1) & 1), 2 * c[2] + ((s >> 2) & 1)]);
        }
        for d in DIRS {
            let n = add(*c, d);
            let Some(w) = r.cell_idx(n[0], n[1], n[2]) else { continue };
            if r.voxels[w].part != part {
                continue;
            }
            // połówka sąsiada przylegająca do nowego woksela
            let axis = d.iter().position(|&x| x != 0).unwrap();
            let half = if d[axis] > 0 { 2 * n[axis] } else { 2 * n[axis] + 1 };
            let (u, v) = match axis {
                0 => (1, 2),
                1 => (0, 2),
                _ => (0, 1),
            };
            for s in 0..4 {
                let mut q = [0; 3];
                q[u] = 2 * n[u] + (s & 1);
                q[v] = 2 * n[v] + ((s >> 1) & 1);
                q[axis] = half;
                set.insert(q);
            }
        }
    }
    let meshes = per_part
        .into_iter()
        .map(|(part, set)| (part, if smooth { smooth_mesh(&set, r.origin, 0.5 * h, 16) } else { voxel_mesh(&set, r.origin, 0.5 * h) }))
        .collect();
    (meshes, added.len())
}

// ------------------------------------------------------------------ odchudzanie

pub struct SlimParams {
    /// Wymagana wytrzymałość jako ułamek wytrzymałości wyjściowej.
    pub keep_strength: f64,
    /// Najwyżej tyle materiału (ułamek objętości) wolno usunąć.
    pub max_remove: f64,
}

/// Wybiera do `budget` wokseli do usunięcia: najmniej wytężone (po uśrednieniu z sąsiadami),
/// zawsze od strony powierzchni, żeby w środku nie powstawały zamknięte pustki.
/// Chroni mocowania, otwory na wkręty, miejsca obciążeń i styki między częściami.
/// Kawałki, które straciłyby połączenie z mocowaniem, też są usuwane.
pub fn slim_select(r: &SimResult, keep: &Keepout, budget: usize) -> Vec<usize> {
    let Some(ln) = r.fail_load_n else { return vec![] };
    let nv = r.voxels.len();
    let u: Vec<f64> = (0..nv).into_par_iter().map(|v| r.util(v, ln)).collect();
    let umax = u.iter().copied().fold(1e-12, f64::max);
    let ijk = |v: usize| r.voxels[v].ijk.map(|x| x as i64);
    // filtr wytężenia (średnia z sąsiedztwa 5×5×5) – bez niego powstaje szachownica i rowki
    let f: Vec<f64> = (0..nv)
        .into_par_iter()
        .map(|v| {
            let [i, j, k] = ijk(v);
            let (mut s, mut n) = (0.0, 0.0);
            for di in -2..=2 {
                for dj in -2..=2 {
                    for dk in -2..=2 {
                        if let Some(w) = r.cell_idx(i + di, j + dj, k + dk) {
                            if r.voxels[w].part == r.voxels[v].part {
                                s += u[w];
                                n += 1.0;
                            }
                        }
                    }
                }
            }
            s / n
        })
        .collect();
    let protected = |v: usize| {
        if r.ignored[v] || r.supported[v] || keep.guarded(r.voxel_center(v)) {
            return true;
        }
        let c = ijk(v);
        DIRS.iter().any(|d| {
            let n = add(c, *d);
            r.cell_idx(n[0], n[1], n[2]).map_or(false, |w| r.voxels[w].part != r.voxels[v].part)
        })
    };
    let mut order: Vec<usize> = (0..nv).filter(|&v| f[v] < 0.5 * umax && !protected(v)).collect();
    order.sort_by(|&a, &b| f[a].total_cmp(&f[b]));
    let mut gone = vec![false; nv];
    let mut out = Vec::new();
    for _ in 0..6 {
        let before = out.len();
        for &v in &order {
            if out.len() >= budget {
                break;
            }
            if gone[v] {
                continue;
            }
            let c = ijk(v);
            let exposed = DIRS.iter().any(|d| {
                let n = add(c, *d);
                r.cell_idx(n[0], n[1], n[2]).map_or(true, |w| gone[w])
            });
            if exposed {
                gone[v] = true;
                out.push(v);
            }
        }
        if out.len() == before || out.len() >= budget {
            break;
        }
    }
    // domknięcie morfologiczne: rowki i dołki węższe niż 3 woksele wracają (nie da się ich ładnie
    // wydrukować, a prawie nic nie ważą) – materiał znika tylko większymi, spójnymi obszarami
    let solid = |c: [i64; 3]| r.cell_idx(c[0], c[1], c[2]).map_or(false, |w| !gone[w]);
    let dilated = |x: [i64; 3]| {
        for di in -1..=1 {
            for dj in -1..=1 {
                for dk in -1..=1 {
                    if solid(add(x, [di, dj, dk])) {
                        return true;
                    }
                }
            }
        }
        false
    };
    let refill: Vec<usize> = out
        .par_iter()
        .copied()
        .filter(|&g| {
            let c = ijk(g);
            (-1..=1).all(|di| (-1..=1).all(|dj| (-1..=1).all(|dk| dilated(add(c, [di, dj, dk])))))
        })
        .collect();
    for g in refill {
        gone[g] = false;
    }
    out.retain(|&v| gone[v]);
    if out.is_empty() {
        return out;
    }
    // odłączone kawałki (bez mocowania) też odpadają
    let mut comp = vec![false; nv];
    for start in 0..nv {
        if gone[start] || comp[start] {
            continue;
        }
        let mut members = vec![];
        let mut st = vec![start];
        comp[start] = true;
        let mut anchored = false;
        while let Some(v) = st.pop() {
            members.push(v);
            anchored |= r.supported[v] || r.ignored[v];
            let c = ijk(v);
            for d in DIRS {
                let n = add(c, d);
                if let Some(w) = r.cell_idx(n[0], n[1], n[2]) {
                    if !gone[w] && !comp[w] {
                        comp[w] = true;
                        st.push(w);
                    }
                }
            }
        }
        if !anchored {
            out.extend(members);
        }
    }
    out
}

/// Odchudza model krokami: usuń najmniej pracujący materiał → policz od nowa → sprawdź wytrzymałość.
/// Krok, po którym model jest za słaby (albo coś odpada), jest cofany, a następny jest mniejszy.
/// `on_step(usunięty ułamek, masa, nośność kg)` jest wołane po każdym udanym kroku.
pub fn slim(
    input: &SimInput,
    base: Arc<SimResult>,
    keep: &Keepout,
    p: &SlimParams,
    progress: Arc<Mutex<fem::Progress>>,
    cancel: Arc<AtomicBool>,
    mut on_step: impl FnMut(f64, f64, f64),
) -> (Arc<SimResult>, SimInput) {
    let Some(fail0) = base.fail_load_n else { return (base, input.clone()) };
    // zapas 5 %: wygładzenie odbudowanej siatki zabiera odrobinę wytrzymałości
    let target = fail0 * (p.keep_strength * 1.05).min(1.0);
    let n0 = base.voxels.len();
    let ignored0 = base.ignored.iter().filter(|&&x| x).count();
    let limit = (n0 as f64 * p.max_remove) as usize;
    let min_step = (n0 / 100).max(8);
    let mut step = (n0 as f64 * 0.08) as usize;
    let mut cur = base;
    let mut input = input.clone();
    let mut removed = 0;
    for _ in 0..24 {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let budget = step.min(limit.saturating_sub(removed));
        if budget < min_step {
            break;
        }
        let sel = slim_select(&cur, keep, budget);
        if sel.is_empty() {
            break;
        }
        let mut trial = input.clone();
        trial.removed.extend(sel.iter().map(|&v| cur.voxel_center(v)));
        let ok = match fem::run(&trial, progress.clone(), cancel.clone()) {
            Ok(r) => {
                let good = r.loads_lost == 0
                    && !r.self_weight_fail
                    && r.ignored.iter().filter(|&&x| x).count() <= ignored0
                    && r.fail_load_n.map_or(true, |f| f >= target);
                good.then_some(r)
            }
            Err(_) => None,
        };
        match ok {
            Some(r) => {
                removed = n0 - r.voxels.len();
                on_step(removed as f64 / n0 as f64, r.mass_kg, r.fail_load_n.map_or(f64::INFINITY, |f| f / fem::G));
                cur = Arc::new(r);
                input = trial;
            }
            None => {
                step /= 2;
                if step < min_step {
                    break;
                }
            }
        }
    }
    (cur, input)
}

/// Siatki części odbudowane z wokseli wyniku (np. po odchudzeniu).
pub fn part_meshes(r: &SimResult, smooth: bool) -> HashMap<u16, TriMesh> {
    let mut per: HashMap<u16, HashSet<[i64; 3]>> = HashMap::new();
    for v in &r.voxels {
        per.entry(v.part).or_default().insert(v.ijk.map(|x| x as i64));
    }
    per.into_par_iter()
        .map(|(p, set)| (p, if smooth { smooth_mesh(&set, r.origin, r.h, 24) } else { voxel_mesh(&set, r.origin, r.h) }))
        .collect()
}

// ------------------------------------------------------------------ siatki z wokseli

/// Ściany zewnętrzne zbioru wokseli: (komórka, kierunek na zewnątrz, 4 narożniki w kolejności obiegu).
fn boundary_faces(cells: &HashSet<[i64; 3]>) -> Vec<([i64; 3], Vec3, [[i64; 3]; 4])> {
    let mut out = Vec::new();
    for &c in cells {
        for (ax, d) in DIRS.iter().enumerate() {
            if cells.contains(&add(c, *d)) {
                continue;
            }
            let a = ax / 2;
            let (u, v) = match a {
                0 => (1, 2),
                1 => (0, 2),
                _ => (0, 1),
            };
            let side = if d[a] > 0 { 1 } else { 0 };
            let corner = |du: i64, dv: i64| {
                let mut k = c;
                k[a] += side;
                k[u] += du;
                k[v] += dv;
                k
            };
            let mut q = [corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)];
            // obieg przeciwnie do wskazówek zegara patrząc z zewnątrz
            let p = |k: [i64; 3]| Vec3::new(k[0] as f32, k[1] as f32, k[2] as f32);
            let n = (p(q[1]) - p(q[0])).cross(p(q[2]) - p(q[0]));
            let out_dir = Vec3::new(d[0] as f32, d[1] as f32, d[2] as f32);
            if n.dot(out_dir) < 0.0 {
                q.swap(1, 3);
            }
            out.push((c, out_dir, q));
        }
    }
    out
}

/// Zamknięta siatka z sumy sześciennych wokseli (tylko ściany zewnętrzne, schodki).
pub fn voxel_mesh(cells: &HashSet<[i64; 3]>, origin: Vec3, h: f32) -> TriMesh {
    let mut m = TriMesh::default();
    let p = |k: [i64; 3]| origin + Vec3::new(k[0] as f32, k[1] as f32, k[2] as f32) * h;
    for (_, _, q) in boundary_faces(cells) {
        m.add_tri(p(q[0]), p(q[1]), p(q[2]));
        m.add_tri(p(q[0]), p(q[2]), p(q[3]));
    }
    m
}

/// Gładka siatka z wokseli: „surface nets” (wierzchołek w każdym narożniku na granicy, położony
/// w środku przecięć krawędzi) i wygładzanie Taubina, które zaokrągla schodki bez kurczenia bryły.
pub fn smooth_mesh(cells: &HashSet<[i64; 3]>, origin: Vec3, h: f32, iters: usize) -> TriMesh {
    let faces = boundary_faces(cells);
    let mut index: HashMap<[i64; 3], u32> = HashMap::new();
    let mut corners: Vec<[i64; 3]> = Vec::new();
    let mut quads: Vec<[u32; 4]> = Vec::with_capacity(faces.len());
    for (_, _, q) in &faces {
        quads.push(q.map(|k| {
            *index.entry(k).or_insert_with(|| {
                corners.push(k);
                corners.len() as u32 - 1
            })
        }));
    }
    // położenie startowe: średnia środków krawędzi siatki dualnej, na których zmienia się „pełne/puste”
    let inside = |c: [i64; 3]| cells.contains(&c);
    let mut pos: Vec<Vec3> = corners
        .par_iter()
        .map(|&k| {
            let mut s = Vec3::ZERO;
            let mut n = 0.0;
            for a in 0..3 {
                let (u, v) = match a {
                    0 => (1, 2),
                    1 => (0, 2),
                    _ => (0, 1),
                };
                for bu in 0..2 {
                    for bv in 0..2 {
                        let mut c0 = k;
                        c0[u] -= bu;
                        c0[v] -= bv;
                        let c1 = c0;
                        c0[a] -= 1;
                        if inside(c0) != inside(c1) {
                            let mut off = Vec3::ZERO;
                            off[u] = 0.5 - bu as f32;
                            off[v] = 0.5 - bv as f32;
                            s += off;
                            n += 1.0;
                        }
                    }
                }
            }
            let k = Vec3::new(k[0] as f32, k[1] as f32, k[2] as f32);
            origin + (k + if n > 0.0 { s / n } else { Vec3::ZERO }) * h
        })
        .collect();
    // sąsiedzi po krawędziach czworokątów
    let mut nb: Vec<Vec<u32>> = vec![Vec::new(); corners.len()];
    for q in &quads {
        for e in 0..4 {
            let (a, b) = (q[e], q[(e + 1) % 4]);
            nb[a as usize].push(b);
            nb[b as usize].push(a);
        }
    }
    for l in &mut nb {
        l.sort_unstable();
        l.dedup();
    }
    let step = |pos: &Vec<Vec3>, f: f32| -> Vec<Vec3> {
        (0..pos.len())
            .into_par_iter()
            .map(|i| {
                let l = &nb[i];
                if l.is_empty() {
                    return pos[i];
                }
                let avg = l.iter().map(|&j| pos[j as usize]).sum::<Vec3>() / l.len() as f32;
                pos[i] + (avg - pos[i]) * f
            })
            .collect()
    };
    for _ in 0..iters {
        pos = step(&pos, 0.5);
        pos = step(&pos, -0.53);
    }
    let mut m = TriMesh { pos, tris: Vec::with_capacity(quads.len() * 2) };
    for q in quads {
        let [a, b, c, d] = q;
        let p = |i: u32| m.pos[i as usize];
        // podział po krótszej przekątnej
        if p(a).distance(p(c)) <= p(b).distance(p(d)) {
            m.tris.push([a, b, c]);
            m.tris.push([a, c, d]);
        } else {
            m.tris.push([a, b, d]);
            m.tris.push([b, c, d]);
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fem::*;
    use crate::scene::{Part, Shape};

    fn hook_input(cells: usize) -> SimInput {
        SimInput {
            parts: vec![PartIn { name: "hak".into(), mesh: TriMesh::example_hook(), e: 3500.0, nu: 0.36, strength: 50.0, density: 1.24e-6, layer: None }],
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
            cells_long: cells,
            removed: vec![],
        }
    }

    fn hook_keep(h: f32) -> Keepout {
        Keepout {
            planes: vec![(Vec3::new(0.0, 40.0, 0.0), -Vec3::Z)],
            tubes: vec![(Vec3::new(0.0, 66.0, 6.0), -Vec3::Z, 4.0 + 0.5 * h), (Vec3::new(0.0, 10.0, 6.0), -Vec3::Z, 4.0 + 0.5 * h)],
            balls: vec![(Vec3::new(0.0, 30.0, 36.0), 6.0 + h)],
        }
    }

    fn count(m: &TriMesh, origin: Vec3, h: f32, dims: [usize; 3]) -> usize {
        let mut owner = vec![-1i16; dims[0] * dims[1] * dims[2]];
        fem::voxelize(m, origin, h, dims, &mut owner, 0);
        owner.iter().filter(|&&o| o >= 0).count()
    }

    #[test]
    fn meshes_voxelize_back() {
        let mut set = HashSet::new();
        for i in 0..6 {
            for j in 0..6 {
                for k in 0..6 {
                    set.insert([i + 2, j + 2, k + 2]);
                }
            }
        }
        assert_eq!(count(&voxel_mesh(&set, Vec3::ZERO, 0.5), Vec3::ZERO, 1.0, [6, 6, 6]), 27);
        // gładka bryła: kostka 10×10×10 wokseli po wygładzeniu wciąż zawiera prawie wszystkie środki
        let mut cube = HashSet::new();
        for i in 0..10 {
            for j in 0..10 {
                for k in 0..10 {
                    cube.insert([i + 1, j + 1, k + 1]);
                }
            }
        }
        let m = smooth_mesh(&cube, Vec3::ZERO, 1.0, 8);
        let n = count(&m, Vec3::ZERO, 1.0, [12, 12, 12]);
        println!("gładka kostka: {n} z 1000 wokseli, {} trójkątów", m.tris.len());
        assert!(n >= 900 && n <= 1000);
        // siatka zamknięta: każda krawędź należy do dwóch trójkątów
        let mut edges: HashMap<(u32, u32), i32> = HashMap::new();
        for t in &m.tris {
            for e in 0..3 {
                let (a, b) = (t[e], t[(e + 1) % 3]);
                *edges.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        assert!(edges.values().all(|&c| c == 2));
    }

    #[test]
    fn reinforcing_the_hook_helps() {
        let mut input = hook_input(60);
        let r = run(&input, Default::default(), Default::default()).unwrap();
        let (meshes, n) = reinforcement(&r, &hook_keep(r.h), 3.0, true);
        assert!(n > 0);
        // tak jak w aplikacji: filament w układzie części
        let mut part = Part::new(0, "hak".into(), Shape::Mesh, TriMesh::example_hook());
        let local = part.to_local(&meshes[&0]);
        part.extra.push(Arc::new(local));
        part.update();
        input.parts[0].mesh = (*part.world).clone();
        let r2 = run(&input, Default::default(), Default::default()).unwrap();
        println!(
            "woksele {} -> {} (+{n}), {:.1} kg -> {:.1} kg",
            r.voxels.len(),
            r2.voxels.len(),
            r.fail_load_n.unwrap() / G,
            r2.fail_load_n.unwrap() / G
        );
        assert!(r2.voxels.len() >= r.voxels.len() + n * 7 / 10);
        assert!(r2.fail_load_n.unwrap() > r.fail_load_n.unwrap() * 1.1);
    }

    #[test]
    fn slimming_keeps_strength() {
        let input = hook_input(36);
        let base = Arc::new(run(&input, Default::default(), Default::default()).unwrap());
        let keep = hook_keep(base.h);
        let p = SlimParams { keep_strength: 0.8, max_remove: 0.5 };
        let (r, _) = slim(&input, base.clone(), &keep, &p, Default::default(), Default::default(), |f, m, kg| {
            println!("usunięto {:.0} %, masa {:.1} g, {kg:.1} kg", f * 100.0, m * 1000.0)
        });
        let (kg0, kg1) = (base.fail_load_n.unwrap() / G, r.fail_load_n.unwrap() / G);
        println!("{:.1} g -> {:.1} g, {kg0:.1} kg -> {kg1:.1} kg", base.mass_kg * 1000.0, r.mass_kg * 1000.0);
        assert!(r.mass_kg < base.mass_kg * 0.9, "powinno ubyć materiału");
        assert!(kg1 >= kg0 * 0.84 - 1e-6);
        // odbudowana gładka siatka daje prawie ten sam model
        let meshes = part_meshes(&r, true);
        let mut again = input.clone();
        again.parts[0].mesh = meshes[&0].clone();
        let r2 = run(&again, Default::default(), Default::default()).unwrap();
        println!("po odbudowie siatki: {:.1} g, {:.1} kg", r2.mass_kg * 1000.0, r2.fail_load_n.unwrap() / G);
        assert!((r2.mass_kg / r.mass_kg - 1.0).abs() < 0.1);
        assert!(r2.fail_load_n.unwrap() / G >= kg0 * 0.75);
    }
}
