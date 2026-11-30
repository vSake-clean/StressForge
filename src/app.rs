//! Interfejs aplikacji StressForge.

use crate::fem::{self, PairKind, Progress, SimResult, SupportMode};
use crate::mesh::TriMesh;
use crate::render::{Camera, DrawItem, MeshBuf, Renderer};
use crate::scene::*;
use crate::sculpt::{self, Keepout};
use crate::theme::{self as t, Icon};
use eframe::egui::{self, Color32, RichText};
use glam::Vec3;
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Select,
    AddLoad,
    NewSupport(SupportMode),
    WallScrew(usize),
    PartScrew,
    Filament,
}

impl Tool {
    fn hint(self) -> &'static str {
        match self {
            Tool::Select => "Kliknij część, aby ją zaznaczyć · przeciągnij, aby obrócić widok",
            Tool::AddLoad => "Kliknij miejsce na modelu, w którym działa ciężar  ·  Esc anuluje",
            Tool::NewSupport(_) => "Kliknij powierzchnię modelu, która dotyka ściany  ·  Esc anuluje",
            Tool::WallScrew(_) => "Kliknij w otwór (wkręt dopasuje się sam) albo w lity materiał  ·  Esc kończy",
            Tool::PartScrew => "Kliknij w otwór lub powierzchnię, w którą wkręcasz wkręt  ·  Esc kończy",
            Tool::Filament => "Klikaj w model, by dodać łatę filamentu w tym miejscu  ·  Esc kończy",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Quality {
    Fast,
    Normal,
    Fine,
}

impl Quality {
    fn cells(self) -> usize {
        match self {
            Quality::Fast => 36,
            Quality::Normal => 60,
            Quality::Fine => 90,
        }
    }
}

struct Hole {
    center: Vec3,
    radius: f32,
    part: usize,
    /// Głębokość krawędzi otworu względem płaszczyzny kliknięcia (wzdłuż osi wkręta).
    rim_depth: f32,
    /// Głębokość dna otworu (∞ = otwór przelotowy).
    seed_depth: f32,
}

enum JobMsg {
    Sim(Result<SimResult, String>),
    /// Kolejny etap niszczenia (symulacja po pęknięciu).
    Stage(Arc<SimResult>),
    ChainDone(String),
    /// Udany krok odchudzania: usunięty ułamek, masa [kg], nośność [kg].
    SlimStep(f64, f64, f64),
    SlimDone(Arc<SimResult>),
}

#[derive(Clone, Copy, PartialEq)]
enum JobKind {
    Sim,
    Chain,
    Slim,
}

/// Krok do cofnięcia.
enum UndoStep {
    /// Dodany filament: id części; czy krok z serii wzmacniania (ma wpis w historii).
    Extra(Vec<u32>, bool),
    /// Zmieniony kształt (odchudzanie): poprzedni kształt, siatka i filament części.
    Geometry(Vec<(u32, Shape, Arc<TriMesh>, Vec<Arc<TriMesh>>)>),
}

struct Job {
    progress: Arc<Mutex<Progress>>,
    cancel: Arc<AtomicBool>,
    rx: Receiver<JobMsg>,
    kind: JobKind,
}

/// Maksymalna liczba kolejnych pęknięć liczonych po pierwszym.
const MAX_STAGES: usize = 8;
/// Maksymalna liczba kroków automatycznego wzmacniania.
const MAX_FIX_STEPS: usize = 8;

pub struct App {
    renderer: Option<Arc<Mutex<Renderer>>>,
    cam: Camera,
    parts: Vec<Part>,
    next_id: u32,
    selected: Option<usize>,
    joints: Vec<Joint>,
    part_screws: Vec<PartScrew>,
    supports: Vec<Support>,
    loads: Vec<Load>,
    gravity_on: bool,
    gravity: usize,
    tool: Tool,
    quality: Quality,
    job: Option<Job>,
    result: Option<Arc<SimResult>>,
    result_id: u64,
    /// Dane wejściowe wyniku (do liczenia dalszych pęknięć).
    input: Option<Arc<fem::SimInput>>,
    /// Kolejne etapy niszczenia; [0] = wynik podstawowy.
    stages: Vec<Arc<SimResult>>,
    /// Wyświetlany etap.
    view: usize,
    chain_end: Option<String>,
    /// Animacja przechodzi przez wszystkie etapy niszczenia.
    chain_play: bool,
    anim_from: f32,
    anim_to: f32,
    anim_dur: f32,
    /// Grubość dodawanego filamentu [mm].
    fix_thickness: f32,
    fix_target: f32,
    /// Trwa automatyczne wzmacnianie do celu [kg].
    auto_fix: Option<f32>,
    /// Następny wynik należy do serii wzmacniania.
    fix_pending: bool,
    /// Nośność [kg] przed i po kolejnych wzmocnieniach.
    fix_history: Vec<(f64, f64)>,
    /// Kroki do cofnięcia: id części, którym dodano filament; czy krok automatyczny.
    undo: Vec<UndoStep>,
    /// Gładkie powierzchnie zamiast schodków z wokseli (wzmocnienia i odchudzanie).
    smooth: bool,
    slim_keep: f32,
    slim_max: f32,
    /// Kolejne kroki odchudzania: usunięty ułamek, masa, nośność.
    slim_log: Vec<(f64, f64, f64)>,
    /// Masa i nośność przed odchudzeniem – czeka na sprawdzający test.
    slim_pending: Option<(f64, f64)>,
    /// Masa i nośność przed i po odchudzeniu.
    slim_summary: Option<(f64, f64, f64, f64)>,
    patch_size: f32,
    patch_thick: f32,
    compare: Option<(u64, Arc<Vec<(usize, Option<f64>, f64)>>)>,
    compare_all: bool,
    stale: bool,
    show_results: bool,
    preview_kg: f32,
    deform: f32,
    anim_start: Option<f64>,
    /// Czas rozpoczęcia animacji złamania.
    broken: Option<f64>,
    crack_cache: Option<(u64, Option<Arc<fem::Crack>>)>,
    result_cache: Option<((u64, u32, u32, u32), Arc<Vec<f32>>, u64)>,
    frame: u64,
    status: String,
    error: Option<String>,
    hover: Option<(usize, Vec3, Vec3)>,
    last_ray: (Vec3, Vec3),
    now: f64,
    shot: Option<(String, u64)>,
}

fn gl_err(e: String) -> Option<Arc<Mutex<Renderer>>> {
    eprintln!("Błąd inicjalizacji OpenGL: {e}");
    None
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        let renderer = cc
            .gl
            .as_ref()
            .and_then(|gl| Renderer::new(gl).map(|r| Arc::new(Mutex::new(r))).map_or_else(gl_err, Some));
        t::setup(&cc.egui_ctx);
        let mut app = App {
            renderer,
            cam: Camera::default(),
            parts: Vec::new(),
            next_id: 0,
            selected: None,
            joints: Vec::new(),
            part_screws: Vec::new(),
            supports: Vec::new(),
            loads: Vec::new(),
            gravity_on: true,
            gravity: 0,
            tool: Tool::Select,
            quality: Quality::Normal,
            job: None,
            result: None,
            result_id: 0,
            input: None,
            stages: Vec::new(),
            view: 0,
            chain_end: None,
            chain_play: false,
            anim_from: 0.0,
            anim_to: 0.0,
            anim_dur: 5.0,
            fix_thickness: 3.0,
            fix_target: 40.0,
            auto_fix: None,
            fix_pending: false,
            fix_history: Vec::new(),
            undo: Vec::new(),
            smooth: true,
            slim_keep: 0.9,
            slim_max: 0.5,
            slim_log: Vec::new(),
            slim_pending: None,
            slim_summary: None,
            patch_size: 12.0,
            patch_thick: 3.0,
            compare: None,
            compare_all: false,
            stale: false,
            show_results: false,
            preview_kg: 0.0,
            deform: 1.0,
            anim_start: None,
            broken: None,
            crack_cache: None,
            result_cache: None,
            frame: 0,
            status: String::new(),
            error: None,
            hover: None,
            last_ray: (Vec3::ZERO, Vec3::Z),
            now: 0.0,
            shot: std::env::var("SF_SHOT").ok().map(|p| (p, 0)),
        };
        app.load_example();
        if let Some(target) = std::env::var("SF_FIX").ok().and_then(|v| v.parse::<f32>().ok()) {
            app.fix_target = target;
            app.begin_fix(true);
        } else if std::env::var("SF_AUTORUN").is_ok() {
            app.start_sim();
        }
        app
    }

    fn gravity_dir(&self) -> Vec3 {
        GRAVITY_DIRS[self.gravity].1
    }

    fn changed(&mut self) {
        if self.result.is_some() {
            self.stale = true;
        }
        self.show_results = false;
        self.anim_start = None;
        self.broken = None;
    }

    fn add_part(&mut self, name: String, shape: Shape, mesh: TriMesh, place_beside: bool) -> usize {
        let mut p = Part::new(self.next_id, name, shape, mesh);
        self.next_id += 1;
        if place_beside {
            let (_, smx) = self.scene_bbox();
            let (mn, mx) = p.world.bbox();
            if !self.parts.is_empty() {
                p.pos.x += smx.x + 10.0 - mn.x;
            } else {
                p.pos.x -= (mn.x + mx.x) * 0.5;
                p.pos.z -= (mn.z + mx.z) * 0.5;
            }
            p.pos.y -= mn.y;
            p.update();
        }
        self.parts.push(p);
        self.selected = Some(self.parts.len() - 1);
        self.changed();
        self.parts.len() - 1
    }

    fn load_example(&mut self) {
        self.clear_scene();
        let i = self.add_part("Hak ścienny".into(), Shape::Mesh, TriMesh::example_hook(), false);
        let part = &self.parts[i];
        let supp = Support {
            floor: false,
            point: Vec3::new(0.0, 40.0, 0.0),
            normal: -Vec3::Z,
            mode: SupportMode::Screws,
            screws: vec![
                WallScrew { at: Anchor::new(part, Vec3::new(0.0, 66.0, 6.0), Vec3::Z), shank: 2.0, head: 4.0, in_hole: false },
                WallScrew { at: Anchor::new(part, Vec3::new(0.0, 10.0, 6.0), Vec3::Z), shank: 2.0, head: 4.0, in_hole: false },
            ],
            depth: 8.0,
            contact_rest: true,
        };
        self.supports.push(supp);
        self.loads.push(Load {
            at: Anchor::new(part, Vec3::new(0.0, 30.0, 36.0), Vec3::Y),
            dir: LoadDir::Gravity,
            kg: 5.0,
            radius: 6.0,
        });
        self.frame_camera();
        self.status = "Wczytano przykład: hak przykręcony dwoma wkrętami, obciążony 5 kg. Kliknij „Uruchom test”.".into();
    }

    fn clear_scene(&mut self) {
        self.parts.clear();
        self.joints.clear();
        self.part_screws.clear();
        self.supports.clear();
        self.loads.clear();
        self.selected = None;
        self.result = None;
        self.stages.clear();
        self.input = None;
        self.fix_history.clear();
        self.undo.clear();
        self.slim_summary = None;
        self.slim_log.clear();
        self.auto_fix = None;
        self.stale = false;
        self.show_results = false;
        self.tool = Tool::Select;
    }

    fn delete_part(&mut self, idx: usize) {
        let id = self.parts[idx].id;
        self.parts.remove(idx);
        self.joints.retain(|j| j.a != id && j.b != id);
        self.part_screws.retain(|s| s.at.part != id);
        self.loads.retain(|l| l.at.part != id);
        for s in &mut self.supports {
            s.screws.retain(|w| w.at.part != id);
        }
        self.selected = None;
        self.changed();
    }

    fn scene_bbox(&self) -> (Vec3, Vec3) {
        if self.parts.is_empty() {
            return (Vec3::new(-50.0, 0.0, -50.0), Vec3::new(50.0, 50.0, 50.0));
        }
        let mut mn = Vec3::splat(f32::INFINITY);
        let mut mx = Vec3::splat(f32::NEG_INFINITY);
        for p in &self.parts {
            let (a, b) = p.world.bbox();
            mn = mn.min(a);
            mx = mx.max(b);
        }
        (mn, mx)
    }

    fn scene_size(&self) -> f32 {
        let (a, b) = self.scene_bbox();
        (b - a).max_element().max(10.0)
    }

    fn floor_y(&self) -> f32 {
        if self.parts.is_empty() { 0.0 } else { self.scene_bbox().0.y }
    }

    fn frame_camera(&mut self) {
        let (a, b) = self.scene_bbox();
        self.cam.target = (a + b) * 0.5;
        self.cam.dist = (b - a).length().max(20.0) * 1.9;
    }

    fn joint_kind(&self, a: u32, b: u32) -> PairKind {
        self.joints
            .iter()
            .find(|j| (j.a == a && j.b == b) || (j.a == b && j.b == a))
            .map_or(PairKind::Glue, |j| j.kind)
    }

    fn set_joint(&mut self, a: u32, b: u32, kind: PairKind) {
        if let Some(j) = self.joints.iter_mut().find(|j| (j.a == a && j.b == b) || (j.a == b && j.b == a)) {
            j.kind = kind;
        } else {
            self.joints.push(Joint { a, b, kind });
        }
    }

    fn touching_pairs(&self) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for i in 0..self.parts.len() {
            let (a0, a1) = self.parts[i].world.bbox();
            for j in i + 1..self.parts.len() {
                let (b0, b1) = self.parts[j].world.bbox();
                let e = 0.5;
                if a0.x <= b1.x + e && b0.x <= a1.x + e && a0.y <= b1.y + e && b0.y <= a1.y + e && a0.z <= b1.z + e && b0.z <= a1.z + e {
                    out.push((i, j));
                }
            }
        }
        out
    }

    fn pick(&self, o: Vec3, d: Vec3) -> Option<(usize, Vec3, Vec3)> {
        let mut best: Option<(f32, usize, Vec3)> = None;
        for (i, p) in self.parts.iter().enumerate() {
            if let Some((t, n)) = p.world.ray_hit(o, d) {
                if best.map_or(true, |b| t < b.0) {
                    best = Some((t, i, n));
                }
            }
        }
        best.map(|(t, i, n)| (i, o + d * t, n))
    }

    /// Opuszcza część w dół, aż oprze się o inną część albo o podłogę (y = 0).
    fn drop_part(&mut self, idx: usize) {
        let me = &self.parts[idx];
        let (mn, _) = me.world.bbox();
        let mut best = mn.y;
        let sample = |m: &TriMesh| -> Vec<Vec3> {
            let step = (m.pos.len() / 1500).max(1);
            m.pos.iter().step_by(step).copied().collect()
        };
        for (j, o) in self.parts.iter().enumerate() {
            if j == idx {
                continue;
            }
            for v in sample(&me.world) {
                if let Some((t, _)) = o.world.ray_hit(v + Vec3::Y * 1e-3, -Vec3::Y) {
                    best = best.min(t - 1e-3);
                }
            }
            for v in sample(&o.world) {
                if let Some((t, _)) = me.world.ray_hit(v - Vec3::Y * 1e-3, Vec3::Y) {
                    best = best.min(t - 1e-3);
                }
            }
        }
        let p = &mut self.parts[idx];
        p.pos.y -= best.max(0.0).min(mn.y.max(best));
        p.update();
        self.changed();
    }

    /// Szuka otworu wokół punktu `p` patrząc wzdłuż osi `a` (kierunek wkręcania).
    /// Zwraca środek i promień otworu, jeśli kliknięto w jego wnętrze.
    fn find_hole(&self, p: Vec3, a: Vec3) -> Option<Hole> {
        find_hole(&self.parts, self.scene_size(), p, a)
    }

    // ------------------------------------------------------------ symulacja

    fn total_kg(&self) -> f32 {
        self.loads.iter().map(|l| l.kg).sum()
    }

    fn build_input(&self) -> fem::SimInput {
        let g = self.gravity_dir();
        let parts: Vec<fem::PartIn> = self
            .parts
            .iter()
            .map(|p| {
                let m = p.mat();
                let f = p.infill_factor() as f64;
                fem::PartIn {
                    name: p.name.clone(),
                    mesh: (*p.world).clone(),
                    e: m.e as f64 * f,
                    nu: m.nu as f64,
                    strength: m.strength as f64 * f,
                    density: m.density as f64 * 1e-6 * f,
                    layer: p.layer_normal().map(|n| (n, p.layer_factor as f64)),
                }
            })
            .collect();
        let idx_of = |id: u32| self.parts.iter().position(|p| p.id == id);
        let pairs = self
            .joints
            .iter()
            .filter_map(|j| Some((idx_of(j.a)?, idx_of(j.b)?, j.kind)))
            .collect();
        let screws = self
            .part_screws
            .iter()
            .filter_map(|s| {
                let (p, n) = s.at.world(&self.parts)?;
                Some(fem::ScrewIn { p, dir: -n, radius: s.head, length: s.length })
            })
            .collect();
        let floor = self.floor_y();
        let supports = self
            .supports
            .iter()
            .map(|s| fem::SupportIn {
                point: if s.floor { Vec3::new(0.0, floor, 0.0) } else { s.point },
                normal: s.normal,
                mode: s.mode,
                screws: s.screws.iter().filter_map(|w| Some((w.at.world(&self.parts)?.0, w.head))).collect(),
                depth: s.depth,
                contact_rest: s.contact_rest,
            })
            .collect();
        let loads = self
            .loads
            .iter()
            .filter_map(|l| {
                let (p, n) = l.at.world(&self.parts)?;
                Some(fem::LoadIn { point: p, force: l.vector(g, n) * l.kg * fem::G as f32, radius: l.radius })
            })
            .collect();
        fem::SimInput {
            parts,
            pairs,
            screws,
            supports,
            loads,
            gravity: self.gravity_on.then_some(g),
            cells_long: self.quality.cells(),
            removed: Vec::new(),
        }
    }

    fn start_sim(&mut self) {
        self.error = None;
        let input = Arc::new(self.build_input());
        self.input = Some(input.clone());
        let progress = Arc::new(Mutex::new(Progress::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let (p2, c2) = (progress.clone(), cancel.clone());
        std::thread::spawn(move || {
            let r = fem::run(&input, p2, c2);
            let _ = tx.send(JobMsg::Sim(r));
        });
        self.job = Some(Job { progress, cancel, rx, kind: JobKind::Sim });
        self.tool = Tool::Select;
    }

    /// Liczy kolejne pęknięcia: usuwa szczelinę i odpadłe kawałki, a resztę liczy od nowa.
    fn start_chain(&mut self) {
        let (Some(input), Some(base)) = (self.input.clone(), self.result.clone()) else { return };
        if self.stale || self.job.is_some() {
            return;
        }
        self.stages.truncate(1);
        self.view = 0;
        self.chain_end = None;
        let progress = Arc::new(Mutex::new(Progress::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let (p2, c2) = (progress.clone(), cancel.clone());
        std::thread::spawn(move || {
            let mut input = (*input).clone();
            let mut cur = base;
            let done = |m: &str| {
                let _ = tx.send(JobMsg::ChainDone(m.to_string()));
            };
            for _ in 0..MAX_STAGES {
                if c2.load(Ordering::Relaxed) {
                    return done("Przerwano.");
                }
                let Some(c) = cur.crack() else {
                    return done("Pozostała część już nie pęka – przenosi obciążenie bez kolejnych pęknięć.");
                };
                let gone: Vec<Vec3> =
                    (0..cur.voxels.len()).filter(|&v| c.in_crack[v] || c.falling[v]).map(|v| cur.voxel_center(v)).collect();
                if gone.len() >= cur.voxels.len() {
                    return done("Cały model odpadł od mocowania.");
                }
                input.removed.extend(gone);
                match fem::run(&input, p2.clone(), c2.clone()) {
                    Err(e) if e.contains("zamocowana") || e.contains("nic nie zostało") => {
                        return done("Model całkowicie oderwał się od mocowania i spadł.");
                    }
                    Err(e) => return done(&format!("Koniec obliczeń: {e}")),
                    Ok(r) => {
                        let lost_all = r.user_load_n <= 0.0 && !input.loads.is_empty();
                        let no_more = r.fail_load_n.is_none();
                        let r = Arc::new(r);
                        let _ = tx.send(JobMsg::Stage(r.clone()));
                        if lost_all {
                            return done("Obciążenie spadło razem z odłamanym kawałkiem – na mocowaniu została reszta modelu.");
                        }
                        if no_more {
                            return done("Pozostała część już nie pęknie przy dowolnym obciążeniu.");
                        }
                        cur = r;
                    }
                }
            }
            done("Osiągnięto limit liczby pęknięć.");
        });
        self.job = Some(Job { progress, cancel, rx, kind: JobKind::Chain });
    }

    fn poll_job(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        let msgs: Vec<JobMsg> = job.rx.try_iter().collect();
        for m in msgs {
            match m {
                JobMsg::Sim(r) => {
                    self.job = None;
                    self.on_result(r);
                }
                JobMsg::Stage(r) => {
                    self.status = format!("Policzono pęknięcie nr {}", self.stages.len() + 1);
                    self.stages.push(r);
                }
                JobMsg::SlimStep(f, m, kg) => {
                    self.slim_log.push((f, m, kg));
                    self.status = format!("Odchudzanie: −{:.0} % materiału, wytrzyma {}", f * 100.0, fmt_kg(kg));
                }
                JobMsg::SlimDone(r) => {
                    self.job = None;
                    self.apply_slim(r);
                }
                JobMsg::ChainDone(m) => {
                    self.job = None;
                    self.status = format!("Symulacja po pęknięciu: {} etapów niszczenia", self.stages.len());
                    self.chain_end = Some(m);
                    if std::env::var("SF_CHAIN").is_ok() {
                        self.view = self.stages.len() - 1;
                    }
                }
            }
        }
    }

    fn on_result(&mut self, r: Result<SimResult, String>) {
        let res = match r {
            Ok(res) => res,
            Err(e) => {
                self.status.clear();
                self.error = Some(e);
                self.auto_fix = None;
                self.fix_pending = false;
                return;
            }
        };
        self.result_id += 1;
        self.stale = false;
        self.show_results = true;
        self.preview_kg = self.total_kg();
        self.deform = 1.0;
        self.anim_start = None;
        self.broken = None;
        self.status = format!("Analiza zakończona: {}", res.info);
        let res = Arc::new(res);
        self.result = Some(res.clone());
        self.stages = vec![res.clone()];
        self.view = 0;
        self.chain_end = None;
        if let Some((m0, kg0)) = self.slim_pending.take() {
            let kg1 = fail_kg(&res);
            self.slim_summary = Some((m0, kg0, res.mass_kg, kg1));
            self.status = format!(
                "Odchudzono: {:.1} g → {:.1} g ({:+.0} %), wytrzyma {}",
                m0 * 1000.0,
                res.mass_kg * 1000.0,
                (res.mass_kg / m0 - 1.0) * 100.0,
                fmt_kg(kg1)
            );
        }
        if std::env::var("SF_CHAIN").is_ok() && self.auto_fix.is_none() {
            self.start_chain();
        }
        if std::env::var("SF_SLIM").is_ok() && self.slim_summary.is_none() && self.undo.is_empty() {
            self.start_slim();
        }
        if !self.fix_pending {
            return;
        }
        self.fix_pending = false;
        let kg = fail_kg(&res);
        self.fix_history.push((kg, res.mass_kg));
        if let Some(target) = self.auto_fix {
            if kg < target as f64 && self.fix_history.len() <= MAX_FIX_STEPS {
                if self.reinforce_step() > 0 {
                    self.fix_pending = true;
                    self.start_sim();
                    return;
                }
                self.status = "Nie da się dodać więcej filamentu w miejscu pęknięcia (ściana, wkręty lub obciążenie blokują).".into();
            } else if kg >= target as f64 {
                self.status = format!("Cel osiągnięty: model wytrzymuje {} po {} wzmocnieniach", fmt_kg(kg), self.fix_history.len() - 1);
            } else {
                self.status = format!("Po {MAX_FIX_STEPS} wzmocnieniach model wytrzymuje {} – zmień materiał albo kształt", fmt_kg(kg));
            }
            self.auto_fix = None;
        }
    }

    /// Wzmacnia model (jednorazowo albo automatycznie aż do celu).
    fn begin_fix(&mut self, auto: bool) {
        self.auto_fix = auto.then_some(self.fix_target);
        let fresh = self.result.is_some() && !self.stale;
        if !fresh {
            // najpierw policz model wyjściowy
            self.fix_history.clear();
            self.fix_pending = true;
            self.start_sim();
            return;
        }
        let r = self.result.clone().unwrap();
        if self.fix_history.is_empty() {
            self.fix_history.push((fail_kg(&r), r.mass_kg));
        }
        if auto && fail_kg(&r) >= self.fix_target as f64 {
            self.auto_fix = None;
            self.status = "Model już osiąga zadany cel.".into();
            return;
        }
        if self.reinforce_step() > 0 {
            self.fix_pending = true;
            self.start_sim();
        } else {
            self.auto_fix = None;
            self.status = "Nie da się dodać filamentu w miejscu pęknięcia (ściana, wkręty lub obciążenie blokują).".into();
        }
    }

    /// Dokleja warstwę filamentu przy przeciążonej powierzchni (wytężenie ≥ 60 % maksimum
    /// przy obciążeniu niszczącym). Omija ścianę/podłogę, otwory na wkręty i miejsce obciążenia.
    /// Zwraca liczbę dodanych wokseli.
    fn reinforce_step(&mut self) -> usize {
        let Some(r) = self.result.clone() else { return 0 };
        if self.stale || r.fail_load_n.is_none() {
            return 0;
        }
        let h = r.h;
        let keep = self.keepout(h, 0.5);
        let (meshes, n) = sculpt::reinforcement(&r, &keep, self.fix_thickness, self.smooth);
        if n == 0 {
            return 0;
        }
        let mut ids = Vec::new();
        for (part, world) in meshes {
            let Some(p) = self.parts.get_mut(part as usize) else { continue };
            let local = p.to_local(&world);
            p.extra.push(Arc::new(local));
            p.update();
            ids.push(p.id);
        }
        self.undo.push(UndoStep::Extra(ids, true));
        self.changed();
        self.status = format!("Dodano {:.1} cm³ filamentu w miejscu pęknięcia", n as f32 * h * h * h / 1000.0);
        n
    }

    /// Ręczna łata filamentu przyklejona do powierzchni w punkcie `p` o normalnej `n`.
    fn add_patch(&mut self, i: usize, p: Vec3, n: Vec3) {
        let n = snap_axis(n);
        let (w, t) = (self.patch_size, self.patch_thick);
        let emb = (0.4 * t).min(1.0);
        let q = glam::Quat::from_rotation_arc(Vec3::Y, n);
        let m = glam::Mat4::from_rotation_translation(q, p + n * (t * 0.5 - emb));
        let world = TriMesh::cuboid(Vec3::new(w, t, w)).transformed(&m);
        let part = &mut self.parts[i];
        let local = part.to_local(&world);
        part.extra.push(Arc::new(local));
        part.update();
        self.undo.push(UndoStep::Extra(vec![part.id], false));
        self.changed();
        self.status = format!("Dodano łatę filamentu {w:.0}×{w:.0}×{t:.1} mm");
    }

    fn undo_fix(&mut self) {
        match self.undo.pop() {
            None => return,
            Some(UndoStep::Extra(ids, auto)) => {
                for id in ids {
                    if let Some(p) = self.parts.iter_mut().find(|p| p.id == id) {
                        p.extra.pop();
                        p.update();
                    }
                }
                if auto && self.fix_history.len() > 1 {
                    self.fix_history.pop();
                }
            }
            Some(UndoStep::Geometry(old)) => {
                for (id, shape, local, extra) in old {
                    if let Some(p) = self.parts.iter_mut().find(|p| p.id == id) {
                        p.shape = shape;
                        p.local = local;
                        p.extra = extra;
                        p.update();
                    }
                }
                self.slim_summary = None;
                self.slim_log.clear();
                self.status = "Przywrócono kształt sprzed odchudzenia".into();
            }
        }
        self.changed();
    }

    /// Strefy chronione: ściana/podłoga, otwory na wkręty i miejsca obciążeń (z zapasem `margin` wokseli).
    fn keepout(&self, h: f32, margin: f32) -> Keepout {
        let floor = self.floor_y();
        let mut keep = Keepout::default();
        keep.planes = self
            .supports
            .iter()
            .map(|s| if s.floor { (Vec3::new(0.0, floor, 0.0), -Vec3::Y) } else { (s.point, s.normal.normalize_or_zero()) })
            .collect();
        for s in &self.supports {
            for w in &s.screws {
                if let Some((p, _)) = w.at.world(&self.parts) {
                    keep.tubes.push((p, s.normal.normalize_or_zero(), w.head + margin * h));
                }
            }
        }
        for s in &self.part_screws {
            if let Some((p, n)) = s.at.world(&self.parts) {
                keep.tubes.push((p, n, s.head + margin * h));
            }
        }
        keep.balls = self.loads.iter().filter_map(|l| Some((l.at.world(&self.parts)?.0, l.radius + margin * h))).collect();
        keep
    }

    /// Odchudzanie w tle: usuwa najmniej pracujący materiał, dopóki model trzyma wymaganą wytrzymałość.
    fn start_slim(&mut self) {
        let (Some(input), Some(base)) = (self.input.clone(), self.result.clone()) else { return };
        if self.stale || self.job.is_some() || base.fail_load_n.is_none() {
            return;
        }
        let keep = self.keepout(base.h, 1.5);
        let params = sculpt::SlimParams { keep_strength: self.slim_keep as f64, max_remove: self.slim_max as f64 };
        self.slim_log.clear();
        self.slim_summary = None;
        let progress = Arc::new(Mutex::new(Progress::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let (p2, c2) = (progress.clone(), cancel.clone());
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let (r, _) = sculpt::slim(&input, base, &keep, &params, p2, c2, move |f, m, kg| {
                let _ = tx2.send(JobMsg::SlimStep(f, m, kg));
            });
            let _ = tx.send(JobMsg::SlimDone(r));
        });
        self.job = Some(Job { progress, cancel, rx, kind: JobKind::Slim });
        self.tool = Tool::Select;
    }

    /// Zastępuje kształt części odchudzonym (odbudowanym z wokseli) i sprawdza go testem.
    fn apply_slim(&mut self, r: Arc<SimResult>) {
        let Some(base) = self.result.clone() else { return };
        if Arc::ptr_eq(&r, &base) || r.voxels.len() == base.voxels.len() {
            self.status = "Nie da się odchudzić bez utraty wymaganej wytrzymałości.".into();
            return;
        }
        let meshes = sculpt::part_meshes(&r, self.smooth);
        let mut old = Vec::new();
        for (pi, world) in meshes {
            let Some(p) = self.parts.get_mut(pi as usize) else { continue };
            old.push((p.id, p.shape.clone(), p.local.clone(), p.extra.clone()));
            p.local = Arc::new(p.to_local(&world));
            p.shape = Shape::Mesh;
            p.extra.clear();
            p.update();
        }
        self.undo.push(UndoStep::Geometry(old));
        self.slim_pending = Some((base.mass_kg, fail_kg(&base)));
        self.changed();
        self.start_sim();
    }

    /// Szacunek nośności tego samego modelu z innych materiałów (gdy wszystkie części mają ten sam materiał).
    fn material_compare(&mut self) -> Option<Arc<Vec<(usize, Option<f64>, f64)>>> {
        let r = self.result.clone()?;
        if let Some((id, c)) = &self.compare {
            if *id == self.result_id {
                return Some(c.clone());
            }
        }
        let p0 = self.parts.first()?;
        if self.parts.iter().any(|p| p.material != p0.material || p.infill != p0.infill) {
            return None;
        }
        let base = p0.mat();
        let infill = p0.infill;
        let f0 = infill_factor(&base, infill);
        let out: Vec<(usize, Option<f64>, f64)> = MATERIALS
            .par_iter()
            .enumerate()
            .map(|(i, m)| {
                let f = infill_factor(m, infill);
                let g = (m.density * f) as f64 / (base.density * f0) as f64;
                let rs = (m.strength * f) as f64 / (base.strength * f0) as f64;
                let kg = r.fail_load_scaled(g, rs, m.printed).map(|n| n / fem::G);
                (i, kg, r.mass_kg * g)
            })
            .collect();
        let out = Arc::new(out);
        self.compare = Some((self.result_id, out.clone()));
        Some(out)
    }

    // ------------------------------------------------------------ panele

    fn ui_parts(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            if t::tool_button(ui, Icon::Folder, "Wczytaj STL / OBJ", false).clicked() {
                if let Some(files) = rfd::FileDialog::new().add_filter("Modele 3D", &["stl", "STL", "obj", "OBJ"]).pick_files() {
                    for f in files {
                        self.import_file(&f);
                    }
                }
            }
            if t::tool_button(ui, Icon::Cube, "Prostopadłościan", false).clicked() {
                let s = Vec3::new(40.0, 10.0, 20.0);
                self.add_part("Prostopadłościan".into(), Shape::Cuboid(s), TriMesh::cuboid(s), true);
            }
            if t::tool_button(ui, Icon::Cylinder, "Walec", false).clicked() {
                self.add_part("Walec".into(), Shape::Cylinder { r: 8.0, h: 30.0 }, TriMesh::cylinder(8.0, 30.0, 40), true);
            }
            if t::tool_button(ui, Icon::Hook, "Przykład", false).on_hover_text("Wczytaj przykładowy hak ścienny").clicked() {
                self.load_example();
            }
            if t::tool_button(ui, Icon::Trash, "Wyczyść", false).on_hover_text("Nowa, pusta scena").clicked() {
                self.clear_scene();
            }
        });
        t::hint(ui, "Możesz też przeciągnąć pliki na okno · jednostki: mm");
        ui.add_space(4.0);

        if self.parts.is_empty() {
            t::callout(ui, Icon::Parts, t::BLUE, "Brak części – wczytaj model albo dodaj bryłę.");
            return;
        }
        let mut sel = self.selected;
        for (i, p) in self.parts.iter().enumerate() {
            let w = ui.available_width();
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 34.0), egui::Sense::click());
            let is_sel = sel == Some(i);
            let painter = ui.painter();
            if is_sel {
                painter.rect(rect, 8.0, t::mix(t::CARD_HI, t::ACCENT, 0.14), egui::Stroke::new(1.0, t::alpha(t::ACCENT, 0.7)));
            } else if resp.hovered() {
                painter.rect_filled(rect, 8.0, t::CARD_HI);
            }
            let c = p.color;
            let col = Color32::from_rgb((c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8);
            painter.rect_filled(egui::Rect::from_center_size(egui::pos2(rect.left() + 16.0, rect.center().y), egui::vec2(12.0, 12.0)), 3.0, col);
            painter.text(egui::pos2(rect.left() + 32.0, rect.center().y), egui::Align2::LEFT_CENTER, &p.name, t::semibold(13.0), t::TEXT);
            let mat = p.mat().name.split(" (").next().unwrap_or("");
            painter.text(egui::pos2(rect.right() - 10.0, rect.center().y), egui::Align2::RIGHT_CENTER, mat, egui::FontId::proportional(11.5), t::TEXT_FAINT);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                sel = Some(i);
            }
        }
        self.selected = sel;

        let Some(i) = self.selected.filter(|&i| i < self.parts.len()) else { return };
        ui.add_space(4.0);
        t::caption(ui, "Właściwości zaznaczonej części");
        let mut changed = false;
        let mut delete = false;
        let mut drop = false;
        let mut duplicate = false;
        let mut export = false;
        let c = self.parts[i].color;
        let accent = Color32::from_rgb((c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8);
        t::sub_card(ui, accent, |ui| {
            let p = &mut self.parts[i];
            ui.spacing_mut().interact_size.x = 62.0;
            t::row(ui, "Nazwa", |ui| ui.add(egui::TextEdit::singleline(&mut p.name).desired_width((ui.available_width() - 12.0).max(60.0))));
            match &mut p.shape {
                Shape::Cuboid(s) => {
                    t::row(ui, "Wymiary", |ui| {
                        for (v, a) in [(&mut s.x, "X "), (&mut s.y, "Y "), (&mut s.z, "Z ")] {
                            changed |= ui.add(egui::DragValue::new(v).speed(0.5).range(0.5..=5000.0).prefix(a)).changed();
                        }
                    });
                }
                Shape::Cylinder { r, h } => {
                    t::row(ui, "Promień", |ui| {
                        changed |= ui.add(egui::DragValue::new(r).speed(0.2).range(0.5..=2000.0).suffix(" mm")).changed();
                        ui.label(RichText::new("wys.").color(t::TEXT_DIM));
                        changed |= ui.add(egui::DragValue::new(h).speed(0.5).range(0.5..=5000.0).suffix(" mm")).changed();
                    });
                }
                Shape::Mesh => {}
            }
            t::row(ui, "Pozycja", |ui| {
                for (v, a) in [(&mut p.pos.x, "X "), (&mut p.pos.y, "Y "), (&mut p.pos.z, "Z ")] {
                    changed |= ui.add(egui::DragValue::new(v).speed(0.5).prefix(a)).changed();
                }
            });
            t::row(ui, "Obrót", |ui| {
                for (v, a) in [(&mut p.rot.x, "X "), (&mut p.rot.y, "Y "), (&mut p.rot.z, "Z ")] {
                    changed |= ui.add(egui::DragValue::new(v).speed(1.0).prefix(a).suffix("°")).changed();
                }
            });
            t::row(ui, "", |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for k in 0..3 {
                    if t::tool_button(ui, Icon::Rotate, ["X", "Y", "Z"][k], false).on_hover_text("Obróć o 90° wokół osi").clicked() {
                        p.rot[k] = (p.rot[k] + 90.0) % 360.0;
                        changed = true;
                    }
                }
            });
            t::row(ui, "Skala", |ui| {
                changed |= ui.add(egui::DragValue::new(&mut p.scale).speed(0.01).range(0.001..=1000.0).prefix("× ")).changed();
            });
            ui.add_space(2.0);
            t::row(ui, "Materiał", |ui| {
                egui::ComboBox::from_id_salt("mat")
                    .width((ui.available_width() - 28.0).max(80.0))
                    .height(460.0)
                    .selected_text(p.mat().name)
                    .show_ui(ui, |ui| {
                        let mut group = "";
                        for (mi, m) in MATERIALS.iter().enumerate() {
                            if m.group != group {
                                group = m.group;
                                ui.add_space(4.0);
                                ui.label(RichText::new(group.to_uppercase()).font(t::semibold(10.5)).color(t::ACCENT_HI));
                            }
                            changed |= ui.selectable_value(&mut p.material, mi, m.name).changed();
                        }
                        ui.add_space(4.0);
                        ui.label(RichText::new("WŁASNY").font(t::semibold(10.5)).color(t::ACCENT_HI));
                        changed |= ui.selectable_value(&mut p.material, CUSTOM, "Własny materiał…").changed();
                    });
            });
            if p.material == CUSTOM {
                let c = &mut p.custom;
                t::row(ui, "Sztywność E", |ui| {
                    changed |= ui.add(egui::DragValue::new(&mut c.e).speed(20.0).range(1.0..=500_000.0).suffix(" MPa")).changed();
                });
                t::row(ui, "Wytrzym. Rm", |ui| {
                    changed |= ui.add(egui::DragValue::new(&mut c.strength).speed(0.5).range(0.1..=3000.0).suffix(" MPa")).changed();
                });
                t::row(ui, "Gęstość", |ui| {
                    changed |= ui.add(egui::DragValue::new(&mut c.density).speed(0.01).range(0.01..=25.0).suffix(" g/cm³")).changed();
                    changed |= ui.add(egui::DragValue::new(&mut c.nu).speed(0.005).range(0.0..=0.49).prefix("ν ")).changed();
                });
                t::row(ui, "", |ui| {
                    changed |= ui.checkbox(&mut c.printed, "wydruk FDM (wypełnienie, warstwy)").changed();
                });
            }
            let m = p.mat();
            t::row(ui, "", |ui| {
                t::hint(ui, &format!("E {:.0} MPa · Rm {:.0} MPa · {:.2} g/cm³", m.e, m.strength, m.density));
            });
            if m.printed {
                t::row(ui, "Warstwy", |ui| {
                    changed |= t::segmented(ui, &mut p.layers, &[(Layers::Off, "Wył."), (Layers::X, "X"), (Layers::Y, "Y"), (Layers::Z, "Z")]);
                });
                if p.layers != Layers::Off {
                    t::row(ui, "", |ui| t::hint(ui, "oś, wzdłuż której rośnie wydruk – w poprzek warstw jest słabszy"));
                    t::row(ui, "Siła warstw", |ui| {
                        ui.spacing_mut().slider_width = (ui.available_width() - 96.0).max(60.0);
                        let mut pct = p.layer_factor * 100.0;
                        if ui.add(egui::Slider::new(&mut pct, 20.0..=100.0).suffix(" %").max_decimals(0)).changed() {
                            p.layer_factor = pct / 100.0;
                            changed = true;
                        }
                    });
                }
            }
            if m.printed {
                t::row(ui, "Wypełnienie", |ui| {
                    ui.spacing_mut().slider_width = (ui.available_width() - 96.0).max(60.0);
                    let mut pct = p.infill * 100.0;
                    if ui.add(egui::Slider::new(&mut pct, 10.0..=100.0).suffix(" %").max_decimals(0)).changed() {
                        p.infill = pct / 100.0;
                        changed = true;
                    }
                });
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                drop = t::tool_button(ui, Icon::Drop, "Połóż", false)
                    .on_hover_text("Opuszcza część w dół, aż oprze się o inną część lub podłogę")
                    .clicked();
                duplicate = t::tool_button(ui, Icon::Copy, "Duplikuj", false).clicked();
                export = t::tool_button(ui, Icon::Export, "STL", false)
                    .on_hover_text("Zapisz część (razem z dodanym filamentem) jako STL do druku")
                    .clicked();
                delete = t::tool_button(ui, Icon::Trash, "Usuń", false).clicked();
            });
            if !p.extra.is_empty() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                    t::paint_icon(ui.painter(), r, Icon::Spool, t::ACCENT_HI);
                    ui.label(RichText::new(format!("Dodany filament: {} wzmocn.", p.extra.len())).color(t::ACCENT_HI));
                    if ui.small_button("usuń wszystkie").clicked() {
                        p.extra.clear();
                        changed = true;
                    }
                });
            }
            if changed {
                p.update();
            }
        });
        if changed {
            self.changed();
        }
        if drop {
            self.drop_part(i);
        }
        if duplicate {
            let p = &self.parts[i];
            let mut np = Part::new(self.next_id, format!("{} (kopia)", p.name), p.shape.clone(), (*p.local).clone());
            np.pos = p.pos + Vec3::new(p.world.bbox().1.x - p.world.bbox().0.x + 5.0, 0.0, 0.0);
            np.rot = p.rot;
            np.scale = p.scale;
            np.material = p.material;
            np.infill = p.infill;
            np.custom = p.custom;
            np.layers = p.layers;
            np.layer_factor = p.layer_factor;
            np.extra = p.extra.clone();
            np.update();
            self.next_id += 1;
            self.parts.push(np);
            self.selected = Some(self.parts.len() - 1);
            self.changed();
        }
        if export {
            let p = &self.parts[i];
            self.export_stl(vec![(*p.world).clone()], &p.name.clone());
        }
        if delete {
            self.delete_part(i);
        }
    }

    fn export_stl(&mut self, meshes: Vec<TriMesh>, name: &str) {
        let Some(path) = rfd::FileDialog::new().add_filter("STL", &["stl"]).set_file_name(format!("{name}.stl")).save_file() else {
            return;
        };
        let mut all = TriMesh::default();
        for m in &meshes {
            all.append(m);
        }
        match all.save_stl(&path) {
            Ok(()) => self.status = format!("Zapisano {}", path.display()),
            Err(e) => self.error = Some(e),
        }
    }

    fn import_file(&mut self, path: &std::path::Path) {
        match TriMesh::load(path) {
            Ok(m) => {
                let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or("Model".into());
                let tris = m.tris.len();
                self.add_part(name.clone(), Shape::Mesh, m, true);
                self.frame_camera();
                self.status = format!("Wczytano „{name}” ({tris} trójkątów)");
            }
            Err(e) => self.error = Some(format!("{}: {e}", path.display())),
        }
    }

    fn ui_joints(&mut self, ui: &mut egui::Ui) {
        let pairs = self.touching_pairs();
        if pairs.is_empty() {
            t::hint(ui, "Brak stykających się części – połóż jedną na drugiej, aby je połączyć.");
        }
        for (i, j) in pairs {
            let (a, b) = (self.parts[i].id, self.parts[j].id);
            let mut k = self.joint_kind(a, b);
            ui.push_id(("joint", a, b), |ui| {
                t::sub_card(ui, t::BLUE, |ui| {
                    ui.label(RichText::new(format!("{}  +  {}", self.parts[i].name, self.parts[j].name)).font(t::semibold(12.5)));
                    t::segmented(ui, &mut k, &[(PairKind::Glue, "Sklejone"), (PairKind::Contact, "Położone"), (PairKind::Free, "Brak")]);
                });
            });
            if k != self.joint_kind(a, b) {
                self.set_joint(a, b, k);
                self.changed();
            }
        }
        ui.add_space(2.0);
        let active = self.tool == Tool::PartScrew;
        if t::tool_button(ui, Icon::Screw, "Dodaj wkręt łączący części", active).clicked() {
            self.tool = if active { Tool::Select } else { Tool::PartScrew };
        }
        let mut remove = None;
        let mut ch = false;
        for (i, s) in self.part_screws.iter_mut().enumerate() {
            ui.push_id(("pscrew", i), |ui| {
                t::sub_card(ui, Color32::from_gray(170), |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("Wkręt {}", i + 1)).font(t::semibold(12.5)));
                        if s.in_hole {
                            t::pill(ui, "w otworze", t::GREEN);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if t::icon_button(ui, Icon::Close, "Usuń wkręt").clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        ch |= diameter(ui, "Ø", &mut s.shank, 1.0..=20.0);
                        ch |= diameter(ui, "łeb Ø", &mut s.head, 2.0..=40.0);
                        ui.label(RichText::new("dł.").color(t::TEXT_DIM));
                        ch |= ui.add(egui::DragValue::new(&mut s.length).speed(0.5).range(2.0..=300.0).suffix(" mm")).changed();
                    });
                });
            });
        }
        if let Some(i) = remove {
            self.part_screws.remove(i);
            ch = true;
        }
        if ch {
            self.changed();
        }
    }

    fn ui_supports(&mut self, ui: &mut egui::Ui) {
        let w = (ui.available_width() - 8.0) / 2.0;
        let mut add_floor = false;
        egui::Grid::new("support_tiles").num_columns(2).spacing(egui::vec2(8.0, 8.0)).show(ui, |ui| {
            if t::tile(ui, Icon::Floor, "Leży", "na podłodze", false, w).clicked() {
                add_floor = true;
            }
            for (k, (mode, icon, title, sub)) in [
                (SupportMode::Screws, Icon::Screw, "Przykręcony", "do ściany"),
                (SupportMode::Glue, Icon::Glue, "Przyklejony", "do ściany"),
                (SupportMode::Contact, Icon::Lean, "Oparty", "o ścianę"),
            ]
            .into_iter()
            .enumerate()
            {
                let active = self.tool == Tool::NewSupport(mode);
                if t::tile(ui, icon, title, sub, active, w).on_hover_text("Potem kliknij powierzchnię modelu, która dotyka ściany").clicked() {
                    self.tool = if active { Tool::Select } else { Tool::NewSupport(mode) };
                }
                if k == 0 {
                    ui.end_row();
                }
            }
        });
        if add_floor {
            self.supports.push(Support {
                floor: true,
                point: Vec3::ZERO,
                normal: -Vec3::Y,
                mode: SupportMode::Contact,
                screws: vec![],
                depth: 10.0,
                contact_rest: true,
            });
            self.changed();
        }
        t::hint(ui, "Ściana i podłoga są niezniszczalne.");
        if self.supports.is_empty() {
            t::callout(ui, Icon::Warn, t::YELLOW, "Model nie jest jeszcze zamocowany.");
        }
        let mut remove = None;
        let mut ch = false;
        let mut tool = self.tool;
        for (i, s) in self.supports.iter_mut().enumerate() {
            let accent = match s.mode {
                SupportMode::Contact => Color32::from_rgb(140, 155, 180),
                SupportMode::Glue => Color32::from_rgb(230, 190, 80),
                SupportMode::Screws => t::BLUE,
            };
            ui.push_id(("sup", i), |ui| {
                t::sub_card(ui, accent, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                        let icon = if s.floor || s.normal.y.abs() > 0.7 { Icon::Floor } else { Icon::Wall };
                        t::paint_icon(ui.painter(), r, icon, accent);
                        ui.label(RichText::new(format!("{}. {}", i + 1, s.label())).font(t::semibold(12.5)));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if t::icon_button(ui, Icon::Close, "Usuń mocowanie").clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                    ch |= t::segmented(ui, &mut s.mode, &[(SupportMode::Contact, "Opiera się"), (SupportMode::Glue, "Klej"), (SupportMode::Screws, "Wkręty")]);
                    if s.mode == SupportMode::Screws {
                        let active = tool == Tool::WallScrew(i);
                        if t::tool_button(ui, Icon::Plus, "Dodaj wkręt (kliknij w otwór lub model)", active).clicked() {
                            tool = if active { Tool::Select } else { Tool::WallScrew(i) };
                        }
                        let mut rm = None;
                        for (k, w) in s.screws.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("#{}", k + 1)).color(t::TEXT_DIM));
                                ch |= diameter(ui, "Ø", &mut w.shank, 1.0..=20.0);
                                ch |= diameter(ui, "łeb", &mut w.head, 2.0..=40.0);
                                if w.in_hole {
                                    t::pill(ui, "otwór", t::GREEN);
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if t::icon_button(ui, Icon::Close, "Usuń wkręt").clicked() {
                                        rm = Some(k);
                                    }
                                });
                            });
                        }
                        if let Some(k) = rm {
                            s.screws.remove(k);
                            ch = true;
                        }
                        t::row(ui, "Grubość", |ui| {
                            ch |= ui.add(egui::DragValue::new(&mut s.depth).speed(0.2).range(1.0..=200.0).suffix(" mm")).changed();
                            t::hint(ui, "mocowanej ścianki");
                        });
                        ch |= t::toggle(ui, &mut s.contact_rest, "Reszta powierzchni opiera się o ścianę");
                        if s.screws.is_empty() {
                            t::callout(ui, Icon::Warn, t::YELLOW, "Dodaj co najmniej jeden wkręt.");
                        }
                    }
                });
            });
        }
        self.tool = tool;
        if let Some(i) = remove {
            self.supports.remove(i);
            if matches!(self.tool, Tool::WallScrew(_)) {
                self.tool = Tool::Select;
            }
            ch = true;
        }
        if ch {
            self.changed();
        }
    }

    fn ui_loads(&mut self, ui: &mut egui::Ui) {
        let active = self.tool == Tool::AddLoad;
        if t::tool_button(ui, Icon::Weight, "Dodaj obciążenie (kliknij w model)", active).clicked() {
            self.tool = if active { Tool::Select } else { Tool::AddLoad };
        }
        let mut remove = None;
        let mut ch = false;
        for (i, l) in self.loads.iter_mut().enumerate() {
            ui.push_id(("load", i), |ui| {
                t::sub_card(ui, Color32::from_rgb(255, 110, 70), |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("Obciążenie {}", i + 1)).font(t::semibold(12.5)));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if t::icon_button(ui, Icon::Close, "Usuń obciążenie").clicked() {
                                remove = Some(i);
                            }
                            t::hint(ui, &format!("{:.0} N", l.kg * 9.81));
                            ui.spacing_mut().interact_size.x = 80.0;
                            ch |= ui
                                .add(egui::DragValue::new(&mut l.kg).speed(0.1).range(0.0..=100000.0).suffix(" kg"))
                                .changed();
                        });
                    });
                    t::row(ui, "Kierunek", |ui| {
                        egui::ComboBox::from_id_salt("dir")
                            .width((ui.available_width() - 28.0).max(80.0))
                            .selected_text(l.dir.name())
                            .show_ui(ui, |ui| {
                                for d in LoadDir::ALL {
                                    ch |= ui.selectable_value(&mut l.dir, d, d.name()).changed();
                                }
                            });
                    });
                    t::row(ui, "Obszar", |ui| {
                        ui.spacing_mut().slider_width = (ui.available_width() - 96.0).max(60.0);
                        ch |= ui.add(egui::Slider::new(&mut l.radius, 1.0..=50.0).suffix(" mm").max_decimals(1)).changed();
                    });
                });
            });
        }
        if let Some(i) = remove {
            self.loads.remove(i);
            ch = true;
        }
        ui.add_space(4.0);
        t::caption(ui, "Grawitacja");
        ch |= t::toggle(ui, &mut self.gravity_on, "Ciężar własny modelu");
        t::row(ui, "Kierunek g", |ui| {
            egui::ComboBox::from_id_salt("gdir")
                .width((ui.available_width() - 28.0).max(80.0))
                .selected_text(GRAVITY_DIRS[self.gravity].0)
                .show_ui(ui, |ui| {
                    for (i, (n, _)) in GRAVITY_DIRS.iter().enumerate() {
                        ch |= ui.selectable_value(&mut self.gravity, i, *n).changed();
                    }
                });
        });
        if ch {
            self.changed();
        }
    }

    fn ui_sim(&mut self, ui: &mut egui::Ui) {
        t::caption(ui, "Dokładność obliczeń");
        t::segmented(ui, &mut self.quality, &[(Quality::Fast, "Szybka"), (Quality::Normal, "Normalna"), (Quality::Fine, "Dokładna")]);
        let h = self.scene_size() / self.quality.cells() as f32;
        t::hint(ui, &format!("Woksel ≈ {h:.2} mm · cienkie ścianki powinny mieć ≥ 2 woksele"));
        ui.add_space(6.0);
        if let Some(job) = &self.job {
            let p = job.progress.lock().unwrap().clone();
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 46.0), egui::Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, 10.0, t::CARD_HI);
            let bar = egui::Rect::from_min_max(egui::pos2(rect.left() + 10.0, rect.bottom() - 14.0), egui::pos2(rect.right() - 10.0, rect.bottom() - 9.0));
            painter.rect_filled(bar, 3.0, Color32::from_rgb(18, 20, 25));
            let fill = egui::Rect::from_min_max(bar.min, egui::pos2(bar.left() + bar.width() * p.frac.clamp(0.02, 1.0), bar.bottom()));
            painter.rect_filled(fill, 3.0, t::ACCENT);
            painter.text(egui::pos2(rect.left() + 10.0, rect.top() + 14.0), egui::Align2::LEFT_CENTER, &p.stage, egui::FontId::proportional(12.0), t::TEXT);
            painter.text(egui::pos2(rect.right() - 10.0, rect.top() + 14.0), egui::Align2::RIGHT_CENTER, format!("{:.0} %", p.frac * 100.0), t::semibold(12.0), t::ACCENT_HI);
            ui.ctx().request_repaint();
            if t::tool_button(ui, Icon::Stop, "Przerwij", false).clicked() {
                job.cancel.store(true, Ordering::Relaxed);
            }
        } else if t::primary_button(ui, Icon::Play, "Uruchom test wytrzymałości", !self.parts.is_empty(), 44.0).clicked() {
            self.start_sim();
        }
        if let Some(e) = &self.error {
            ui.add_space(4.0);
            t::callout(ui, Icon::Warn, t::RED, e);
        }
    }

    fn ui_results(&mut self, ui: &mut egui::Ui) {
        let Some(r) = self.result.clone() else {
            ui.add_space(10.0);
            ui.vertical_centered(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(44.0, 44.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 12.0, t::CARD_HI);
                t::paint_icon(ui.painter(), rect.shrink(12.0), Icon::Bolt, t::TEXT_FAINT);
                ui.label(RichText::new("Brak wyników").font(t::semibold(14.0)).color(t::TEXT_DIM));
                t::hint(ui, "Ustaw mocowanie i obciążenie, a potem uruchom test.");
            });
            ui.add_space(10.0);
            return;
        };
        if self.stale {
            t::callout(ui, Icon::Warn, t::YELLOW, "Scena się zmieniła – wyniki są nieaktualne. Uruchom test ponownie.");
            ui.add_space(4.0);
        }
        let total = self.total_kg() as f64;
        let w = ui.available_width();

        // ---- werdykt
        if r.self_weight_fail {
            t::caption(ui, "Werdykt");
            ui.label(RichText::new("Pęka pod własnym ciężarem").font(t::bold(22.0)).color(t::RED));
            t::pill(ui, "ZNISZCZONY", t::RED);
        } else if let Some(f) = r.fail_load_n {
            let kg = f / fem::G;
            let sf = if total > 0.0 { kg / total } else { f64::INFINITY };
            let (col, verdict) = if sf >= 2.0 {
                (t::GREEN, "BEZPIECZNIE")
            } else if sf >= 1.0 {
                (t::YELLOW, "NA GRANICY")
            } else {
                (t::RED, "PĘKNIE")
            };
            t::caption(ui, "Wytrzyma do");
            ui.horizontal(|ui| {
                ui.label(RichText::new(fmt_kg(kg)).font(t::bold(40.0)).color(col));
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.add_space(14.0);
                    if total > 0.0 {
                        t::pill(ui, verdict, col);
                    }
                });
            });
            if self.loads.len() > 1 {
                t::hint(ui, "łącznie wszystkich obciążeń, w zadanych proporcjach");
            }
            if total > 0.0 {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Współczynnik bezpieczeństwa").color(t::TEXT_DIM));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("× {sf:.2}")).font(t::semibold(15.0)).color(col));
                    });
                });
                t::safety_gauge(ui, sf);
            }
        } else if r.user_load_n > 0.0 {
            t::caption(ui, "Werdykt");
            ui.label(RichText::new("Nie do zniszczenia").font(t::bold(24.0)).color(t::GREEN));
            t::hint(ui, "Obciążenie przechodzi prosto w podporę – model nie pęknie.");
        } else {
            t::caption(ui, "Werdykt");
            ui.label(RichText::new(format!("Ciężar własny: {:.1} % wytężenia", r.self_weight_util * 100.0)).font(t::semibold(15.0)));
        }

        // ---- statystyki
        let ln = self.preview_kg as f64 * fem::G;
        let (u, _) = r.max_util(ln);
        let max_d = (0..r.node_pos.len()).map(|n| r.displacement(n, ln).length()).fold(0.0f32, f32::max);
        ui.add_space(6.0);
        let sw = (w - 8.0) / 2.0;
        egui::Grid::new("stats").num_columns(2).spacing(egui::vec2(8.0, 8.0)).show(ui, |ui| {
            t::stat(ui, "Masa modelu", &format!("{:.0} g", r.mass_kg * 1000.0), t::TEXT, sw);
            t::stat(ui, "Zadane obciążenie", &fmt_kg(total), t::TEXT, sw);
            ui.end_row();
            let uc = if u >= 1.0 { t::RED } else if u >= 0.5 { t::YELLOW } else { t::GREEN };
            t::stat(ui, &format!("Wytężenie przy {}", fmt_kg(self.preview_kg as f64)), &format!("{:.0} %", u * 100.0), uc, sw);
            t::stat(ui, "Maks. ugięcie", &format!("{max_d:.2} mm"), t::BLUE, sw);
            ui.end_row();
        });
        for wmsg in &r.warnings {
            ui.add_space(2.0);
            t::callout(ui, Icon::Warn, t::YELLOW, wmsg);
        }

        // ---- podgląd
        ui.add_space(8.0);
        t::caption(ui, "Podgląd w 3D");
        t::toggle(ui, &mut self.show_results, "Mapa naprężeń");
        let max_kg = r.fail_load_n.map(|f| (f / fem::G) as f32 * 1.2).unwrap_or(total as f32 * 3.0).max(total as f32).max(1.0);
        if self.loads.is_empty() {
            self.preview_kg = 0.0;
        } else {
            t::row(ui, "Obciążenie", |ui| {
                ui.spacing_mut().slider_width = (ui.available_width() - 96.0).max(60.0);
                if ui.add(egui::Slider::new(&mut self.preview_kg, 0.0..=max_kg).suffix(" kg")).changed() {
                    self.anim_start = None;
                    self.broken = None;
                }
            });
        }
        t::row(ui, "Ugięcia ×", |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 96.0).max(60.0);
            ui.add(egui::Slider::new(&mut self.deform, 0.0..=3.0).max_decimals(1));
        });
        ui.add_space(4.0);
        let can_anim = r.fail_load_n.is_some();
        if t::primary_button(ui, Icon::Crack, "Animuj aż do pęknięcia", can_anim, 38.0).clicked() {
            self.view = 0;
            self.chain_play = false;
            self.start_anim(ui.input(|i| i.time));
        }
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            if t::tool_button(ui, Icon::Reset, "Zadane obciążenie", false).clicked() {
                self.view = 0;
                self.preview_kg = total as f32;
                self.anim_start = None;
                self.broken = None;
                self.chain_play = false;
            }
            if t::tool_button(ui, Icon::Report, "Zapisz raport", false).on_hover_text("Zapisz podsumowanie testu do pliku tekstowego").clicked() {
                self.save_report();
            }
        });
        ui.add_space(8.0);
        t::hint(ui, &r.info);
        let layered = self.parts.iter().any(|p| p.layer_normal().is_some());
        t::hint(
            ui,
            if layered {
                "Wynik to szacunek (liniowa MES). Uwzględniono słabsze połączenie warstw wydruku."
            } else {
                "Wynik to szacunek (liniowa MES). Wydruki są słabsze w poprzek warstw – ustaw „Warstwy” przy części albo przyjmij zapas ×2."
            },
        );
    }

    fn shown(&self) -> Option<Arc<SimResult>> {
        self.stages.get(self.view).cloned().or_else(|| self.result.clone())
    }

    fn view_key(&self) -> u64 {
        self.result_id * 64 + self.view as u64
    }

    /// Obciążenie [kg], przy którym pękł poprzedni etap (najwyższe osiągnięte dotąd).
    fn level_before(&self, k: usize) -> f32 {
        self.stages[..k.min(self.stages.len())]
            .iter()
            .filter_map(|r| r.fail_load_n)
            .map(|f| (f / fem::G) as f32)
            .fold(0.0, f32::max)
    }

    /// Rusza animację obciążania aż do pęknięcia w wyświetlanym etapie.
    fn start_anim(&mut self, now: f64) {
        let k = self.view.min(self.stages.len().saturating_sub(1));
        let from = self.level_before(k);
        let fail = self.stages.get(k).and_then(|r| r.fail_load_n).map(|f| (f / fem::G) as f32);
        self.anim_from = from;
        self.anim_to = fail.unwrap_or(from).max(from);
        self.anim_dur = if k == 0 {
            5.0
        } else if fail.map_or(true, |f| f <= from * 1.001) {
            0.4
        } else {
            3.0
        };
        self.anim_start = Some(now);
        self.broken = None;
        self.show_results = true;
    }

    fn ui_chain(&mut self, ui: &mut egui::Ui) {
        let Some(base) = self.result.clone() else {
            t::hint(ui, "Najpierw uruchom test wytrzymałości.");
            return;
        };
        if base.fail_load_n.is_none() {
            t::hint(ui, "Model nie pęka – nie ma czego symulować dalej.");
            return;
        }
        t::hint(ui, "Po pęknięciu szczelina i odłamane kawałki znikają, a reszta jest liczona od nowa – aż obciążenie spadnie albo model się rozpadnie.");
        ui.add_space(4.0);
        let running = self.job.as_ref().map_or(false, |j| j.kind == JobKind::Chain);
        if running {
            let job = self.job.as_ref().unwrap();
            let p = job.progress.lock().unwrap().clone();
            ui.label(RichText::new(format!("Liczę pęknięcie nr {} – {}", self.stages.len() + 1, p.stage)).color(t::TEXT_DIM));
            ui.add(egui::ProgressBar::new(p.frac).desired_height(6.0).fill(t::ACCENT));
            if t::tool_button(ui, Icon::Stop, "Przerwij", false).clicked() {
                job.cancel.store(true, Ordering::Relaxed);
            }
            ui.ctx().request_repaint();
        } else if t::primary_button(ui, Icon::Chain, "Symuluj dalej po pęknięciu", !self.stale && self.job.is_none(), 38.0).clicked() {
            self.start_chain();
        }
        if self.stages.len() <= 1 && self.chain_end.is_none() {
            return;
        }
        ui.add_space(6.0);
        t::caption(ui, "Przebieg niszczenia");
        let n0 = base.voxels.len().max(1) as f32;
        let mut pick = None;
        let mut level = 0.0f32;
        let last = self.stages.len() - 1;
        for (k, r) in self.stages.iter().enumerate() {
            let fail = r.fail_load_n.map(|f| (f / fem::G) as f32);
            let left = r.voxels.len() as f32 / n0 * 100.0;
            let (title, value, col) = match fail {
                Some(f) if k > 0 && f <= level * 1.001 => (format!("Pęknięcie {} – od razu (lawinowo)", k + 1), fmt_kg(level as f64), t::RED),
                Some(f) => (format!("Pęknięcie {}", k + 1), fmt_kg(f as f64), if k == 0 { t::YELLOW } else { t::ACCENT_HI }),
                None if r.user_load_n <= 0.0 => ("Obciążenie odpadło".to_string(), "koniec".into(), t::TEXT_DIM),
                None => ("Reszta już nie pęka".to_string(), "koniec".into(), t::GREEN),
            };
            if let Some(f) = fail {
                level = level.max(f);
            }
            let mut sub = if k == 0 { "cały model".to_string() } else { format!("zostało {left:.0} % modelu") };
            if r.loads_lost > 0 && r.user_load_n > 0.0 {
                sub += &format!(" · odpadło obciążeń: {}", r.loads_lost);
            }
            let w = ui.available_width();
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 40.0), egui::Sense::click());
            let sel = self.view == k;
            let painter = ui.painter();
            if sel {
                painter.rect(rect, 8.0, t::mix(t::CARD_HI, t::ACCENT, 0.14), egui::Stroke::new(1.0, t::alpha(t::ACCENT, 0.7)));
            } else if resp.hovered() {
                painter.rect_filled(rect, 8.0, t::CARD_HI);
            }
            let c = egui::pos2(rect.left() + 18.0, rect.center().y);
            if k < last {
                painter.line_segment([c + egui::vec2(0.0, 9.0), egui::pos2(c.x, rect.bottom() + 2.0)], egui::Stroke::new(1.5, t::BORDER));
            }
            painter.circle(c, 9.0, t::alpha(col, 0.2), egui::Stroke::new(1.5, col));
            painter.text(c, egui::Align2::CENTER_CENTER, format!("{}", k + 1), t::bold(10.0), col);
            painter.text(egui::pos2(rect.left() + 36.0, rect.top() + 13.0), egui::Align2::LEFT_CENTER, title, t::semibold(12.5), t::TEXT);
            painter.text(egui::pos2(rect.left() + 36.0, rect.top() + 28.0), egui::Align2::LEFT_CENTER, sub, egui::FontId::proportional(11.0), t::TEXT_FAINT);
            painter.text(egui::pos2(rect.right() - 10.0, rect.center().y), egui::Align2::RIGHT_CENTER, value, t::semibold(13.0), col);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Pokaż ten etap w 3D").clicked() {
                pick = Some(k);
            }
        }
        if let Some(k) = pick {
            self.view = k;
            self.anim_start = None;
            self.broken = None;
            self.chain_play = false;
            self.show_results = true;
            self.preview_kg = self.level_before(k).max(self.stages[k].fail_load_n.map_or(0.0, |f| (f / fem::G) as f32 * 0.98));
        }
        if let Some(m) = &self.chain_end {
            ui.add_space(4.0);
            t::callout(ui, Icon::Crack, t::BLUE, m);
        }
        let first = fail_kg(&base);
        let max = self.level_before(self.stages.len());
        ui.add_space(4.0);
        if max > first as f32 * 1.01 {
            t::callout(
                ui,
                Icon::Shield,
                t::GREEN,
                &format!("Po pierwszym pęknięciu ({}) model trzyma jeszcze – całkowite zniszczenie przy {}.", fmt_kg(first), fmt_kg(max as f64)),
            );
        } else if self.stages.len() > 1 {
            t::callout(ui, Icon::Warn, t::RED, "Pęka lawinowo – po pierwszym pęknięciu nie utrzyma już nawet tego obciążenia.");
        }
        ui.add_space(4.0);
        if t::primary_button(ui, Icon::Play, "Animuj całe niszczenie", self.job.is_none() && !self.stale, 38.0).clicked() {
            self.view = 0;
            self.chain_play = true;
            self.start_anim(ui.input(|i| i.time));
        }
    }

    fn ui_fix(&mut self, ui: &mut egui::Ui) {
        t::hint(ui, "Program znajduje miejsce pęknięcia i dokleja tam filament (pogrubia przeciążone ścianki). Omija ścianę, otwory na wkręty i miejsce obciążenia.");
        ui.add_space(4.0);
        t::row(ui, "Grubość", |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 96.0).max(60.0);
            ui.add(egui::Slider::new(&mut self.fix_thickness, 1.0..=10.0).suffix(" mm").max_decimals(1));
        });
        t::toggle(ui, &mut self.smooth, "Gładkie powierzchnie (bez schodków)");
        let busy = self.job.is_some();
        let has = self.result.as_ref().map_or(false, |r| r.fail_load_n.is_some()) || self.result.is_none();
        if t::primary_button(ui, Icon::Spool, "Wzmocnij miejsce pęknięcia", !busy && has && !self.parts.is_empty(), 38.0).clicked() {
            self.begin_fix(false);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Cel").color(t::TEXT_DIM));
            ui.add(egui::DragValue::new(&mut self.fix_target).speed(0.5).range(0.1..=100_000.0).suffix(" kg"));
            if t::tool_button(ui, Icon::Target, "Wzmacniaj aż do celu", self.auto_fix.is_some())
                .on_hover_text(format!("Powtarza: test → dodaj filament, aż model wytrzyma cel (maks. {MAX_FIX_STEPS} kroków)"))
                .clicked()
                && !busy
            {
                self.begin_fix(true);
            }
        });
        if let Some(target) = self.auto_fix {
            ui.add_space(2.0);
            t::callout(ui, Icon::Spool, t::ACCENT, &format!("Wzmacnianie do {} – krok {}", fmt_kg(target as f64), self.fix_history.len().max(1)));
        }
        if self.fix_history.len() > 1 {
            ui.add_space(6.0);
            t::caption(ui, "Efekt wzmocnienia");
            let (kg0, m0) = self.fix_history[0];
            let (kg1, m1) = *self.fix_history.last().unwrap();
            let sw = (ui.available_width() - 8.0) / 2.0;
            egui::Grid::new("fixstats").num_columns(2).spacing(egui::vec2(8.0, 8.0)).show(ui, |ui| {
                t::stat(ui, "Przed", &fmt_kg(kg0), t::TEXT, sw);
                let gain = (kg1 / kg0 - 1.0) * 100.0;
                t::stat(ui, &format!("Teraz ({:+.0} %)", gain), &fmt_kg(kg1), if gain > 0.0 { t::GREEN } else { t::RED }, sw);
                ui.end_row();
                t::stat(ui, "Dodany filament", &format!("+{:.1} g", (m1 - m0) * 1000.0), t::ACCENT_HI, sw);
                t::stat(ui, "Kroków", &format!("{}", self.fix_history.len() - 1), t::TEXT, sw);
                ui.end_row();
            });
            let steps: Vec<String> = self.fix_history.iter().map(|(k, _)| fmt_kg(*k)).collect();
            t::hint(ui, &steps.join("  >  "));
        }
        ui.add_space(8.0);
        t::caption(ui, "Ręcznie");
        let on = self.tool == Tool::Filament;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            if t::tool_button(ui, Icon::Spool, "Pędzel filamentu", on).on_hover_text("Klikaj w model, by doklejać łaty filamentu").clicked() {
                self.tool = if on { Tool::Select } else { Tool::Filament };
            }
            if t::tool_button(ui, Icon::Undo, "Cofnij", false).on_hover_text("Usuń ostatnio dodany filament").clicked() {
                self.undo_fix();
            }
        });
        t::row(ui, "Łata", |ui| {
            ui.add(egui::DragValue::new(&mut self.patch_size).speed(0.2).range(2.0..=200.0).suffix(" mm"));
            ui.label(RichText::new("grubość").color(t::TEXT_DIM));
            ui.add(egui::DragValue::new(&mut self.patch_thick).speed(0.1).range(0.4..=50.0).suffix(" mm"));
        });
        ui.add_space(6.0);
        let any = self.parts.iter().any(|p| !p.extra.is_empty());
        if t::tool_button(ui, Icon::Export, "Eksportuj model do druku (STL)", false)
            .on_hover_text("Wszystkie części razem z dodanym filamentem w jednym pliku STL")
            .clicked()
        {
            let meshes = self.parts.iter().map(|p| (*p.world).clone()).collect();
            self.export_stl(meshes, if any { "model_wzmocniony" } else { "model" });
        }
    }

    fn ui_slim(&mut self, ui: &mut egui::Ui) {
        t::hint(ui, "Usuwa materiał tam, gdzie prawie nie pracuje, i liczy test od nowa – krok po kroku, dopóki model trzyma wymaganą wytrzymałość. Mocowania, otwory na wkręty i miejsca obciążeń zostają nietknięte.");
        ui.add_space(4.0);
        let base = self.result.clone();
        let kg0 = base.as_ref().map(|r| fail_kg(r));
        t::row(ui, "Zachowaj", |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 96.0).max(60.0);
            let mut pct = self.slim_keep * 100.0;
            if ui.add(egui::Slider::new(&mut pct, 50.0..=100.0).suffix(" %").max_decimals(0)).changed() {
                self.slim_keep = pct / 100.0;
            }
        });
        if let Some(kg) = kg0.filter(|k| k.is_finite()) {
            t::row(ui, "", |ui| t::hint(ui, &format!("wytrzymałości – model ma trzymać ≥ {}", fmt_kg(kg * self.slim_keep as f64))));
        }
        t::row(ui, "Usuń maks.", |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 96.0).max(60.0);
            let mut pct = self.slim_max * 100.0;
            if ui.add(egui::Slider::new(&mut pct, 10.0..=80.0).suffix(" %").max_decimals(0)).changed() {
                self.slim_max = pct / 100.0;
            }
        });
        t::toggle(ui, &mut self.smooth, "Gładkie powierzchnie (bez schodków)");
        ui.add_space(4.0);
        let running = self.job.as_ref().map_or(false, |j| j.kind == JobKind::Slim);
        if running {
            let job = self.job.as_ref().unwrap();
            let p = job.progress.lock().unwrap().clone();
            let txt = match self.slim_log.last() {
                Some((f, _, kg)) => format!("Krok {}: −{:.0} % materiału, wytrzyma {}", self.slim_log.len(), f * 100.0, fmt_kg(*kg)),
                None => format!("Pierwszy krok – {}", p.stage),
            };
            ui.label(RichText::new(txt).color(t::TEXT_DIM));
            ui.add(egui::ProgressBar::new(p.frac).desired_height(6.0).fill(t::ACCENT));
            if t::tool_button(ui, Icon::Stop, "Zakończ tutaj", false).on_hover_text("Zatrzymaj i zostaw dotychczasowy wynik").clicked() {
                job.cancel.store(true, Ordering::Relaxed);
            }
            ui.ctx().request_repaint();
        } else {
            let ok = base.as_ref().map_or(false, |r| r.fail_load_n.is_some()) && !self.stale && self.job.is_none();
            if t::primary_button(ui, Icon::Lattice, "Odchudź model", ok, 38.0).clicked() {
                self.start_slim();
            }
            if base.is_none() || self.stale {
                t::hint(ui, "Najpierw uruchom test – odchudzanie zaczyna od aktualnego wyniku.");
            } else if base.as_ref().map_or(false, |r| r.fail_load_n.is_none()) {
                t::hint(ui, "Model nie pęka przy żadnym obciążeniu – nie ma punktu odniesienia.");
            }
        }
        if let Some((m0, kg0, m1, kg1)) = self.slim_summary {
            ui.add_space(6.0);
            t::caption(ui, "Efekt odchudzenia");
            let sw = (ui.available_width() - 8.0) / 2.0;
            egui::Grid::new("slimstats").num_columns(2).spacing(egui::vec2(8.0, 8.0)).show(ui, |ui| {
                t::stat(ui, "Masa przed", &format!("{:.1} g", m0 * 1000.0), t::TEXT, sw);
                t::stat(ui, &format!("Masa po ({:+.0} %)", (m1 / m0 - 1.0) * 100.0), &format!("{:.1} g", m1 * 1000.0), t::GREEN, sw);
                ui.end_row();
                t::stat(ui, "Wytrzymałość przed", &fmt_kg(kg0), t::TEXT, sw);
                let col = if kg1 >= kg0 * self.slim_keep as f64 * 0.97 { t::GREEN } else { t::YELLOW };
                t::stat(ui, "Wytrzymałość po", &fmt_kg(kg1), col, sw);
                ui.end_row();
            });
            if m0 > 0.0 && kg0.is_finite() && kg1.is_finite() {
                let gain = (kg1 / m1) / (kg0 / m0);
                t::hint(ui, &format!("Wytrzymałość na gram filamentu: ×{gain:.2}"));
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                if t::tool_button(ui, Icon::Undo, "Przywróć kształt", false).clicked() {
                    self.undo_fix();
                }
                if t::tool_button(ui, Icon::Export, "Eksportuj STL", false).clicked() {
                    let meshes = self.parts.iter().map(|p| (*p.world).clone()).collect();
                    self.export_stl(meshes, "model_odchudzony");
                }
            });
        }
        t::hint(ui, "Kształt jest odbudowywany z wokseli – do druku użyj dokładności „Dokładna”, żeby zachować szczegóły.");
    }

    fn ui_compare(&mut self, ui: &mut egui::Ui) {
        if self.result.is_none() {
            t::hint(ui, "Najpierw uruchom test – potem zobaczysz, ile wytrzyma ten sam model z innych materiałów.");
            return;
        }
        if self.stale {
            t::hint(ui, "Wyniki są nieaktualne – uruchom test ponownie.");
            return;
        }
        let Some(list) = self.material_compare() else {
            t::hint(ui, "Porównanie działa, gdy wszystkie części mają ten sam materiał i wypełnienie.");
            return;
        };
        let mut rows: Vec<_> = list.iter().copied().collect();
        rows.sort_by(|a, b| b.1.unwrap_or(f64::INFINITY).total_cmp(&a.1.unwrap_or(f64::INFINITY)));
        let max = rows.iter().filter_map(|r| r.1).fold(1e-9, f64::max);
        let total = self.total_kg() as f64;
        let cur = self.parts[0].material;
        let n = if self.compare_all { rows.len() } else { 8 };
        let mut pick = None;
        for &(i, kg, mass) in rows.iter().take(n) {
            let m = &MATERIALS[i];
            let w = ui.available_width();
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 34.0), egui::Sense::click());
            let painter = ui.painter();
            if i == cur {
                painter.rect(rect, 7.0, t::mix(t::CARD_HI, t::ACCENT, 0.14), egui::Stroke::new(1.0, t::alpha(t::ACCENT, 0.7)));
            } else if resp.hovered() {
                painter.rect_filled(rect, 7.0, t::CARD_HI);
            }
            let col = match kg {
                None => t::GREEN,
                Some(k) if total <= 0.0 => if k > 0.0 { t::BLUE } else { t::RED },
                Some(k) if k >= 2.0 * total => t::GREEN,
                Some(k) if k >= total => t::YELLOW,
                _ => t::RED,
            };
            painter.text(egui::pos2(rect.left() + 10.0, rect.top() + 11.0), egui::Align2::LEFT_CENTER, m.name, t::semibold(12.0), t::TEXT);
            let bar_w = (rect.width() - 120.0).max(40.0);
            let frac = kg.map_or(1.0, |k| (k / max) as f32).clamp(0.0, 1.0);
            let bar = egui::Rect::from_min_size(egui::pos2(rect.left() + 10.0, rect.top() + 22.0), egui::vec2(bar_w, 5.0));
            painter.rect_filled(bar, 2.5, t::alpha(t::TEXT_FAINT, 0.25));
            painter.rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2(bar_w * frac, 5.0)), 2.5, col);
            painter.text(egui::pos2(rect.right() - 10.0, rect.top() + 11.0), egui::Align2::RIGHT_CENTER, kg.map_or("nie pęka".into(), fmt_kg), t::semibold(12.5), col);
            painter.text(egui::pos2(rect.right() - 10.0, rect.top() + 25.0), egui::Align2::RIGHT_CENTER, format!("{:.0} g", mass * 1000.0), egui::FontId::proportional(10.5), t::TEXT_FAINT);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("{} – kliknij, by użyć tego materiału", m.group)).clicked() {
                pick = Some(i);
            }
        }
        if let Some(i) = pick {
            for p in &mut self.parts {
                p.material = i;
            }
            self.changed();
            self.status = format!("Materiał zmieniony na {} – uruchom test, aby policzyć dokładnie", MATERIALS[i].name);
        }
        ui.add_space(4.0);
        let label = if self.compare_all { "Pokaż mniej".to_string() } else { format!("Pokaż wszystkie ({})", rows.len()) };
        if ui.small_button(label).clicked() {
            self.compare_all = !self.compare_all;
        }
        t::hint(ui, "Szacunek bez ponownego liczenia: ten sam kształt i wypełnienie, inny materiał. Metale do granicy plastyczności.");
    }

    fn save_report(&mut self) {
        let Some(r) = self.result.clone() else { return };
        let Some(path) = rfd::FileDialog::new().add_filter("Tekst", &["txt"]).set_file_name("raport_stressforge.txt").save_file() else {
            return;
        };
        let mut o = String::new();
        use std::fmt::Write as _;
        let _ = writeln!(o, "StressForge – raport z testu wytrzymałości\n");
        let _ = writeln!(o, "CZĘŚCI");
        for p in &self.parts {
            let m = p.mat();
            let _ = write!(o, "  - {}: {}", p.name, m.name);
            if m.printed {
                let _ = write!(o, ", wypełnienie {:.0} %", p.infill * 100.0);
                if p.layers != Layers::Off {
                    let _ = write!(o, ", warstwy (siła między warstwami {:.0} %)", p.layer_factor * 100.0);
                }
            }
            if !p.extra.is_empty() {
                let _ = write!(o, ", dodany filament: {} wzmocn.", p.extra.len());
            }
            let _ = writeln!(o);
        }
        let _ = writeln!(o, "\nMOCOWANIA");
        for s in &self.supports {
            let _ = writeln!(o, "  - {} ({} wkrętów)", s.label(), s.screws.len());
        }
        let _ = writeln!(o, "\nOBCIĄŻENIA");
        for (i, l) in self.loads.iter().enumerate() {
            let _ = writeln!(o, "  {}. {} – {}", i + 1, fmt_kg(l.kg as f64), l.dir.name());
        }
        let _ = writeln!(o, "  grawitacja: {}", if self.gravity_on { GRAVITY_DIRS[self.gravity].0 } else { "wyłączona" });
        let _ = writeln!(o, "\nWYNIK");
        let total = self.total_kg() as f64;
        if r.self_weight_fail {
            let _ = writeln!(o, "  Pęka pod własnym ciężarem.");
        } else if let Some(f) = r.fail_load_n {
            let kg = f / fem::G;
            let _ = writeln!(o, "  Wytrzyma do: {}", fmt_kg(kg));
            if total > 0.0 {
                let _ = writeln!(o, "  Zadane obciążenie: {} – współczynnik bezpieczeństwa × {:.2}", fmt_kg(total), kg / total);
            }
        } else {
            let _ = writeln!(o, "  Nie pęka (obciążenie przechodzi prosto w podporę).");
        }
        if let Some(v) = r.fail_voxel {
            let p = r.voxel_center(v);
            let _ = writeln!(o, "  Miejsce pęknięcia: x {:.1}, y {:.1}, z {:.1} mm", p.x, p.y, p.z);
        }
        let _ = writeln!(o, "  Masa modelu: {:.1} g", r.mass_kg * 1000.0);
        if self.stages.len() > 1 {
            let _ = writeln!(o, "\nPO PĘKNIĘCIU");
            for (k, s) in self.stages.iter().enumerate() {
                match s.fail_load_n {
                    Some(f) => {
                        let _ = writeln!(o, "  {}. pęknięcie przy {}", k + 1, fmt_kg(f / fem::G));
                    }
                    None => {
                        let _ = writeln!(o, "  {}. dalej nie pęka", k + 1);
                    }
                }
            }
            if let Some(m) = &self.chain_end {
                let _ = writeln!(o, "  {m}");
            }
        }
        if self.fix_history.len() > 1 {
            let _ = writeln!(o, "\nWZMOCNIENIE FILAMENTEM");
            for (i, (kg, m)) in self.fix_history.iter().enumerate() {
                let _ = writeln!(o, "  krok {i}: {} (masa {:.1} g)", fmt_kg(*kg), m * 1000.0);
            }
        }
        if !r.warnings.is_empty() {
            let _ = writeln!(o, "\nUWAGI");
            for w in &r.warnings {
                let _ = writeln!(o, "  - {w}");
            }
        }
        let _ = writeln!(o, "\nObliczenia: {}", r.info);
        let _ = writeln!(o, "Wynik to szacunek inżynierski (liniowa MES na wokselach).");
        match std::fs::write(&path, o) {
            Ok(()) => self.status = format!("Zapisano raport: {}", path.display()),
            Err(e) => self.error = Some(format!("Nie można zapisać raportu: {e}")),
        }
    }

    fn toolbar(&mut self, ctx: &egui::Context, rect: egui::Rect) {
        egui::Area::new(egui::Id::new("toolbar"))
            .pivot(egui::Align2::CENTER_TOP)
            .fixed_pos(rect.center_top() + egui::vec2(0.0, 12.0))
            .show(ctx, |ui| {
                t::overlay_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let tools = [
                            (Tool::Select, Icon::Cursor, "Widok", "Obracanie i zaznaczanie"),
                            (Tool::AddLoad, Icon::Weight, "Obciążenie", "Kliknij w model, by dodać ciężar"),
                            (Tool::NewSupport(SupportMode::Screws), Icon::Screw, "Przykręć", "Przykręć do ściany: kliknij powierzchnię przy ścianie"),
                            (Tool::NewSupport(SupportMode::Glue), Icon::Glue, "Przyklej", "Przyklej do ściany: kliknij powierzchnię przy ścianie"),
                            (Tool::NewSupport(SupportMode::Contact), Icon::Lean, "Oprzyj", "Oprzyj o ścianę: kliknij powierzchnię przy ścianie"),
                            (Tool::PartScrew, Icon::Link, "Wkręt", "Wkręt łączący części"),
                            (Tool::Filament, Icon::Spool, "Filament", "Doklej łatę filamentu w klikniętym miejscu"),
                        ];
                        let compact = rect.width() < 900.0;
                        for (tool, icon, label, tip) in tools {
                            let sel = self.tool == tool || (tool == Tool::NewSupport(SupportMode::Screws) && matches!(self.tool, Tool::WallScrew(_)));
                            let resp = if compact {
                                t::tool_icon(ui, icon, sel).on_hover_text(format!("{label} – {tip}"))
                            } else {
                                t::tool_button(ui, icon, label, sel).on_hover_text(tip)
                            };
                            if resp.clicked() {
                                self.tool = if sel && tool != Tool::Select { Tool::Select } else { tool };
                            }
                        }
                        let (r, _) = ui.allocate_exact_size(egui::vec2(9.0, 26.0), egui::Sense::hover());
                        ui.painter().line_segment([r.center_top(), r.center_bottom()], egui::Stroke::new(1.0, t::BORDER));
                        let floor = if compact {
                            t::tool_icon(ui, Icon::Floor, false)
                        } else {
                            t::tool_button(ui, Icon::Floor, "Podłoga", false)
                        };
                        if floor.on_hover_text("Model leży na podłodze").clicked() {
                            self.supports.push(Support {
                                floor: true,
                                point: Vec3::ZERO,
                                normal: -Vec3::Y,
                                mode: SupportMode::Contact,
                                screws: vec![],
                                depth: 10.0,
                                contact_rest: true,
                            });
                            self.changed();
                        }
                    });
                });
            });
    }

    // ------------------------------------------------------------ widok 3D

    /// Skala ugięć liczona z wyniku podstawowego – taka sama dla wszystkich etapów niszczenia.
    fn auto_deform_scale(&self, shown: &SimResult, ln: f64) -> f32 {
        let base = self.result.clone();
        let r: &SimResult = base.as_deref().unwrap_or(shown);
        let ref_n = r.fail_load_n.filter(|f| *f > 0.0).unwrap_or(ln.max(1.0));
        let md = (0..r.node_pos.len()).map(|n| r.displacement(n, ref_n).length()).fold(0.0f32, f32::max);
        if md <= 0.0 {
            return 1.0;
        }
        // przy obciążeniu niszczącym ugięcie pokazujemy jako ~6% rozmiaru modelu, ale nigdy mniej niż rzeczywiste
        (0.06 * r.size / md).max(1.0)
    }

    fn crack(&mut self, r: &SimResult) -> Option<Arc<fem::Crack>> {
        let key = self.view_key();
        if let Some((id, c)) = &self.crack_cache {
            if *id == key {
                return c.clone();
            }
        }
        let c = r.crack().map(Arc::new);
        self.crack_cache = Some((key, c.clone()));
        c
    }

    /// Kierunek, w którym spada oderwany kawałek.
    fn fall_dir(&self) -> Vec3 {
        if self.gravity_on {
            return self.gravity_dir();
        }
        let s: Vec3 = self
            .loads
            .iter()
            .filter_map(|l| Some(l.vector(self.gravity_dir(), l.at.world(&self.parts)?.1) * l.kg))
            .sum();
        if s.length() > 1e-6 { s.normalize() } else { -Vec3::Y }
    }

    fn result_mesh(&mut self, r: &SimResult, brk: Option<f32>) -> (Arc<Vec<f32>>, u64) {
        let key = (self.view_key(), self.preview_kg.to_bits(), self.deform.to_bits(), brk.map_or(u32::MAX, f32::to_bits));
        if let Some((k, d, v)) = &self.result_cache {
            if *k == key {
                return (d.clone(), *v);
            }
        }
        let ln = self.preview_kg as f64 * fem::G;
        let scale = self.auto_deform_scale(r, ln) * self.deform;
        let mut buf = MeshBuf::default();
        let faces: [([i64; 3], [usize; 4]); 6] = [
            ([-1, 0, 0], [0, 2, 6, 4]),
            ([1, 0, 0], [1, 5, 7, 3]),
            ([0, -1, 0], [0, 4, 5, 1]),
            ([0, 1, 0], [2, 3, 7, 6]),
            ([0, 0, -1], [0, 1, 3, 2]),
            ([0, 0, 1], [4, 6, 7, 5]),
        ];
        // złamanie: odrywane kawałki obracają się wokół szczeliny i spadają
        let crack = brk.and_then(|_| self.crack(r));
        let t = brk.unwrap_or(0.0).min(2.5);
        let fall = self.fall_dir();
        let (pivot, rot, drop) = match &crack {
            Some(c) => {
                let mut axis = c.normal.cross(fall);
                if axis.length() < 1e-3 {
                    axis = c.normal.any_orthogonal_vector();
                }
                let ang = (0.9 * t * t).min(1.4);
                (c.pivot, glam::Quat::from_axis_angle(axis.normalize(), ang), fall * r.size * 0.35 * t * t)
            }
            None => (Vec3::ZERO, glam::Quat::IDENTITY, Vec3::ZERO),
        };
        let moved = |vi: usize, x: Vec3| -> Vec3 {
            match &crack {
                Some(c) if c.falling[vi] => pivot + rot * (x - pivot) + drop,
                _ => x,
            }
        };
        for (vi, v) in r.voxels.iter().enumerate() {
            if crack.as_ref().map_or(false, |c| c.in_crack[vi]) {
                continue;
            }
            let col = if r.ignored[vi] { [0.4, 0.4, 0.4, 1.0] } else { heat(r.util(vi, ln) as f32) };
            let [i, j, k] = v.ijk.map(|x| x as i64);
            for (d, c) in &faces {
                let nb = r.cell_idx(i + d[0], j + d[1], k + d[2]);
                if let Some(n) = nb {
                    let split = crack.as_ref().map_or(false, |c| c.in_crack[n] || c.falling[n] != c.falling[vi]);
                    if r.voxels[n].part == v.part && !split {
                        continue;
                    }
                }
                let p = c.map(|ci| {
                    let n = v.nodes[ci] as usize;
                    moved(vi, r.node_pos[n] + r.displacement(n, ln) * scale)
                });
                buf.quad(p[0], p[1], p[2], p[3], col);
            }
        }
        // odłamki ze szczeliny
        if let Some(c) = &crack {
            for (k, &vi) in c.slab.iter().take(600).enumerate() {
                let hsh = |s: u32| {
                    let x = (vi as u32).wrapping_mul(2654435761).wrapping_add(s.wrapping_mul(40503)) ^ (k as u32 * 977);
                    ((x >> 8) % 1000) as f32 / 500.0 - 1.0
                };
                let rnd = Vec3::new(hsh(1), hsh(2), hsh(3));
                let side = if hsh(4) > 0.0 { 1.0 } else { -1.0 };
                let p0 = r.voxel_center(vi);
                let p = p0 + (rnd * 0.6 + c.normal * side * 0.5) * r.size * 0.3 * t + fall * r.size * 0.4 * t * t;
                let half = r.h * 0.45 * (1.0 - t / 2.6).max(0.0);
                if half > 0.0 {
                    let q = glam::Quat::from_axis_angle(rnd.normalize_or_zero().any_orthogonal_vector().normalize_or(Vec3::X), t * 6.0 * hsh(5));
                    buf.cube(p, half, q, [1.0, 0.45 + 0.2 * hsh(6), 0.1, 1.0]);
                }
            }
        }
        let ver = self.frame;
        let data = Arc::new(buf.data);
        self.result_cache = Some((key, data.clone(), ver));
        (data, ver)
    }

    fn build_scene(&mut self) -> (Vec<DrawItem>, Vec<(Vec3, String, Color32)>) {
        let mut items = Vec::new();
        let mut labels = Vec::new();
        let size = self.scene_size();
        let floor = self.floor_y();
        let (smn, smx) = self.scene_bbox();
        let center = (smn + smx) * 0.5;
        let g = self.gravity_dir();
        let frame = self.frame;
        let show_res = self.show_results && self.result.is_some();

        // podłoga – siatka
        let mut grid = MeshBuf::default();
        let step = nice_step(size / 8.0);
        let n = 12;
        let c0 = Vec3::new((center.x / step).round() * step, floor, (center.z / step).round() * step);
        for i in -n..=n {
            let t = i as f32 * step;
            let col = if i == 0 { [0.45, 0.45, 0.5, 1.0] } else { [0.27, 0.28, 0.31, 1.0] };
            grid.line(c0 + Vec3::new(t, 0.0, -(n as f32) * step), c0 + Vec3::new(t, 0.0, n as f32 * step), col);
            grid.line(c0 + Vec3::new(-(n as f32) * step, 0.0, t), c0 + Vec3::new(n as f32 * step, 0.0, t), col);
        }
        items.push(DrawItem { key: 1, version: frame, data: Arc::new(grid.data), lines: true, transparent: false, unlit: true });

        // części
        for (i, p) in self.parts.iter().enumerate().filter(|_| !show_res) {
            let sel = self.selected == Some(i) && !show_res;
            let mut c = p.color;
            if sel {
                c = [c[0] * 0.6 + 0.4, c[1] * 0.6 + 0.3, c[2] * 0.6 + 0.05];
            }
            let alpha = if show_res { 0.12 } else { 1.0 };
            let mut buf = MeshBuf::default();
            let fil = if sel { [1.0, 0.68, 0.38] } else { [0.98, 0.55, 0.22] };
            for t in 0..p.world.tris.len() {
                let (a, b, cc) = p.world.tri(t);
                let col = if t >= p.base_tris { fil } else { c };
                buf.tri(a, b, cc, [col[0], col[1], col[2], alpha]);
            }
            items.push(DrawItem {
                key: 1000 + p.id as u64,
                version: p.version * 4 + sel as u64 * 2 + show_res as u64,
                data: Arc::new(buf.data),
                lines: false,
                transparent: show_res,
                unlit: false,
            });
        }

        // wyniki
        if show_res {
            let r = self.shown().unwrap();
            let brk = self.broken.map(|tb| (self.now - tb) as f32);
            let (data, ver) = self.result_mesh(&r, brk);
            items.push(DrawItem { key: 2, version: ver, data, lines: false, transparent: false, unlit: false });
            let ln = self.preview_kg as f64 * fem::G;
            if let Some(fv) = r.fail_voxel {
                let fail_n = r.fail_load_n.unwrap_or(0.0);
                if self.broken.is_some() {
                    if let Some(c) = self.crack(&r) {
                        labels.push((c.pivot, "PĘKNIĘCIE".to_string(), Color32::from_rgb(255, 120, 120)));
                    }
                } else if ln + 1e-6 >= fail_n || r.self_weight_fail {
                    let p = r.voxel_center(fv);
                    let mut m = MeshBuf::default();
                    m.sphere(p, r.h * 1.6, [1.0, 0.1, 0.6, 1.0]);
                    items.push(DrawItem { key: 3, version: frame, data: Arc::new(m.data), lines: false, transparent: false, unlit: true });
                    labels.push((p, "Tu pęknie".to_string(), Color32::from_rgb(255, 120, 200)));
                } else {
                    let p = r.voxel_center(fv);
                    labels.push((p, "najsłabsze miejsce".to_string(), Color32::from_rgb(255, 200, 120)));
                }
            }
        }

        // nakładki: podpory, wkręty, obciążenia
        let mut ov = MeshBuf::default();
        let mut tr = MeshBuf::default();
        let r_arrow = size * 0.012;
        for (si, s) in self.supports.iter().enumerate() {
            let (pt, nrm) = if s.floor { (Vec3::new(center.x, floor, center.z), -Vec3::Y) } else { (s.point, s.normal) };
            let pc = center + nrm * (pt - center).dot(nrm);
            let col = match s.mode {
                SupportMode::Contact => [0.55, 0.6, 0.7, 0.35],
                SupportMode::Glue => [0.9, 0.75, 0.3, 0.35],
                SupportMode::Screws => [0.5, 0.65, 0.9, 0.35],
            };
            tr.plane(pc + nrm * 0.05, nrm, size * 1.6, col);
            labels.push((pc + nrm * 0.05, format!("{}. {}", si + 1, s.label()), Color32::from_rgb(170, 190, 230)));
            for w in &s.screws {
                if let Some((p, _)) = w.at.world(&self.parts) {
                    // rzut punktu na płaszczyznę ściany – wkręt wchodzi w ścianę
                    let into = p - nrm * (p - pc).dot(nrm);
                    let start = p - nrm * 1.0;
                    let end = into + nrm * (w.shank * 6.0);
                    ov.cylinder(start, end, w.shank * 0.9, [0.75, 0.75, 0.78, 1.0]);
                    ov.cylinder(start - nrm * 1.5, start, w.head, [0.85, 0.85, 0.9, 1.0]);
                }
            }
        }
        for s in &self.part_screws {
            if let Some((p, n)) = s.at.world(&self.parts) {
                let d = -n;
                ov.cylinder(p - d * 1.0, p + d * s.length, s.shank * 0.9, [0.75, 0.75, 0.78, 1.0]);
                ov.cylinder(p - d * 2.5, p - d * 1.0, s.head, [0.85, 0.85, 0.9, 1.0]);
            }
        }
        let anim_scale = if show_res && self.total_kg() > 0.0 { self.preview_kg / self.total_kg() } else { 1.0 };
        let loads_gone = show_res && (self.broken.is_some() || self.shown().map_or(false, |r| r.user_load_n <= 0.0));
        for (li, l) in self.loads.iter().enumerate().filter(|_| !loads_gone) {
            if let Some((p, n)) = l.at.world(&self.parts) {
                let d = l.vector(g, n);
                let len = size * 0.28;
                ov.arrow(p - d * len, p, r_arrow, [1.0, 0.35, 0.2, 1.0]);
                tr.sphere(p, l.radius, [1.0, 0.4, 0.2, 0.25]);
                let kg = l.kg * if show_res { anim_scale } else { 1.0 };
                labels.push((p - d * len, format!("{}: {}", li + 1, fmt_kg(kg as f64)), Color32::from_rgb(255, 150, 110)));
            }
        }
        if self.gravity_on {
            let base = Vec3::new(smx.x, smx.y, smx.z) + Vec3::new(size * 0.25, 0.0, 0.0);
            ov.arrow(base - g * size * 0.25, base, r_arrow * 0.8, [0.7, 0.45, 1.0, 1.0]);
            labels.push((base - g * size * 0.25, "g".into(), Color32::from_rgb(200, 160, 255)));
        }
        if let Some((_, p, n)) = self.hover {
            if self.tool != Tool::Select {
                let col = [0.3, 1.0, 0.5, 1.0];
                match self.tool {
                    Tool::AddLoad => ov.arrow(p - g * size * 0.2, p, r_arrow, col),
                    Tool::NewSupport(_) => {
                        let nn = snap_axis(n);
                        tr.plane(p + nn * 0.1, nn, size * 0.5, [0.3, 1.0, 0.5, 0.35]);
                    }
                    Tool::Filament => {
                        let nn = snap_axis(n);
                        tr.cylinder(p, p + nn * self.patch_thick, self.patch_size * 0.5, [1.0, 0.55, 0.22, 0.55]);
                    }
                    _ => ov.cylinder(p + n * 2.0, p - n * 10.0, r_arrow * 0.8, col),
                }
                ov.sphere(p, r_arrow * 1.3, col);
            }
        }
        items.push(DrawItem { key: 4, version: frame, data: Arc::new(ov.data), lines: false, transparent: false, unlit: false });
        items.push(DrawItem { key: 5, version: frame, data: Arc::new(tr.data), lines: false, transparent: true, unlit: false });
        (items, labels)
    }

    fn viewport(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        t::gradient(ui.painter(), rect, Color32::from_rgb(46, 52, 64), Color32::from_rgb(17, 19, 24));

        // sterowanie kamerą / przesuwanie części
        let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
        if resp.dragged_by(egui::PointerButton::Primary) {
            let moving = (shift || ctrl) && self.selected.is_some() && self.tool == Tool::Select;
            if moving {
                if let (Some(i), Some(pos)) = (self.selected, resp.interact_pointer_pos()) {
                    let prev = pos - resp.drag_delta();
                    let (o1, d1) = self.cam.ray(rect, prev);
                    let (o2, d2) = self.cam.ray(rect, pos);
                    let p = &mut self.parts[i];
                    let delta = if shift && !ctrl {
                        let y = p.pos.y;
                        let hit = |o: Vec3, d: Vec3| o + d * ((y - o.y) / d.y);
                        if d1.y.abs() > 1e-3 && d2.y.abs() > 1e-3 { hit(o2, d2) - hit(o1, d1) } else { Vec3::ZERO }
                    } else {
                        let fwd = self.cam.target - self.cam.eye();
                        let nrm = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
                        let hit = |o: Vec3, d: Vec3| o + d * ((p.pos - o).dot(nrm) / d.dot(nrm));
                        Vec3::new(0.0, (hit(o2, d2) - hit(o1, d1)).y, 0.0)
                    };
                    if delta.is_finite() && delta.length() < 1e4 {
                        p.pos += delta;
                        p.update();
                        self.changed();
                    }
                }
            } else {
                self.cam.orbit(resp.drag_delta());
            }
        }
        if resp.dragged_by(egui::PointerButton::Secondary) || resp.dragged_by(egui::PointerButton::Middle) {
            self.cam.pan(resp.drag_delta(), rect);
        }
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.cam.zoom(scroll);
            }
        }

        // wskazywanie
        self.hover = None;
        if let Some(pos) = resp.hover_pos() {
            if self.tool != Tool::Select || resp.clicked() {
                let (o, d) = self.cam.ray(rect, pos);
                self.last_ray = (o, d);
                self.hover = self.pick(o, d);
            }
        }
        if resp.clicked() {
            self.click(self.hover);
        }

        // rysowanie
        self.now = ui.input(|i| i.time);
        if let Some(t0) = self.anim_start {
            let t = ((self.now - t0) / self.anim_dur.max(0.05) as f64).min(1.0) as f32;
            self.preview_kg = self.anim_from + (self.anim_to - self.anim_from) * t;
            if t >= 1.0 {
                self.anim_start = None;
                if self.shown().map_or(false, |r| r.fail_load_n.is_some()) {
                    self.broken = Some(self.now);
                }
            }
            ui.ctx().request_repaint();
        }
        // całe niszczenie: po pęknięciu przechodzimy do kolejnego etapu
        if self.chain_play && self.anim_start.is_none() {
            match self.broken {
                Some(tb) if self.now - tb > 2.2 && self.view + 1 < self.stages.len() => {
                    self.view += 1;
                    self.start_anim(self.now);
                }
                Some(_) => {}
                None => self.chain_play = false,
            }
            ui.ctx().request_repaint();
        }
        let brk_t = self.broken.map(|tb| (self.now - tb) as f32);
        if brk_t.map_or(false, |t| t < 2.7) {
            ui.ctx().request_repaint();
        }
        // wstrząs kamery w chwili pęknięcia
        let saved_cam = self.cam.clone();
        if let Some(t) = brk_t.filter(|t| *t < 0.4) {
            let a = self.scene_size() * 0.012 * (1.0 - t / 0.4);
            let w = t * 90.0;
            self.cam.target += Vec3::new(w.sin(), (w * 1.3).cos(), (w * 0.7).sin()) * a;
        }
        let (items, labels) = self.build_scene();
        if let Some(renderer) = &self.renderer {
            let renderer = renderer.clone();
            let vp = self.cam.view_proj(rect.aspect_ratio());
            let eye = self.cam.eye();
            let cb = egui::PaintCallback {
                rect,
                callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |_info, painter| {
                    renderer.lock().unwrap().paint(painter.gl(), vp, eye, &items);
                })),
            };
            ui.painter().add(cb);
        } else {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Brak OpenGL – nie można wyświetlić widoku 3D", egui::FontId::proportional(18.0), Color32::RED);
        }
        let painter = ui.painter_at(rect);
        // etykiety 3D
        for (p, text, col) in labels {
            if let Some(s) = self.cam.project(rect, p) {
                let galley = painter.layout_no_wrap(text, t::semibold(12.0), t::TEXT);
                let r = egui::Align2::CENTER_BOTTOM
                    .anchor_size(s - egui::vec2(0.0, 8.0), galley.size() + egui::vec2(20.0, 0.0))
                    .expand2(egui::vec2(0.0, 4.0));
                painter.rect(r, 20.0, Color32::from_rgba_unmultiplied(18, 21, 27, 225), egui::Stroke::new(1.0, t::alpha(col, 0.55)));
                painter.circle_filled(egui::pos2(r.left() + 9.0, r.center().y), 3.0, col);
                painter.galley(egui::pos2(r.left() + 16.0, r.top() + 4.0), galley, t::TEXT);
            }
        }
        // wskaźnik osi
        {
            let c = rect.left_bottom() + egui::vec2(46.0, -46.0);
            painter.circle(c, 34.0, Color32::from_rgba_unmultiplied(18, 21, 27, 190), egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(70, 78, 94, 140)));
            let view = glam::Mat4::look_at_rh(self.cam.eye(), self.cam.target, Vec3::Y);
            let mut axes = [(Vec3::X, "X", t::RED), (Vec3::Y, "Y", t::GREEN), (Vec3::Z, "Z", t::BLUE)]
                .map(|(a, n, col)| (view.transform_vector3(a), n, col));
            axes.sort_by(|a, b| a.0.z.total_cmp(&b.0.z));
            for (d, name, col) in axes {
                let e = c + egui::vec2(d.x, -d.y) * 24.0;
                painter.line_segment([c, e], egui::Stroke::new(2.0, col));
                painter.circle_filled(e, 8.0, col);
                painter.text(e, egui::Align2::CENTER_CENTER, name, t::bold(10.0), Color32::from_rgb(15, 17, 21));
            }
        }
        // podpowiedź narzędzia (w trybie wyników miejsce zajmuje legenda)
        if self.tool != Tool::Select || !self.show_results {
            let hint = self.tool.hint();
            let active = self.tool != Tool::Select;
            let col = if active { t::ACCENT_HI } else { t::TEXT_DIM };
            let galley = painter.layout_no_wrap(hint.to_string(), egui::FontId::proportional(12.5), col);
            let r = egui::Align2::CENTER_BOTTOM
                .anchor_size(rect.center_bottom() - egui::vec2(0.0, 16.0), galley.size() + egui::vec2(28.0, 14.0));
            let fill = if active { Color32::from_rgba_unmultiplied(48, 32, 20, 235) } else { Color32::from_rgba_unmultiplied(18, 21, 27, 200) };
            painter.rect(r, 20.0, fill, egui::Stroke::new(1.0, if active { t::alpha(t::ACCENT, 0.6) } else { Color32::from_rgba_unmultiplied(70, 78, 94, 120) }));
            painter.galley(r.min + egui::vec2(14.0, 7.0), galley, col);
        }
        // legenda mapy naprężeń
        if self.show_results {
            if let Some(r) = &self.shown() {
                let box_r = egui::Rect::from_min_size(rect.right_bottom() - egui::vec2(276.0, 92.0), egui::vec2(260.0, 76.0));
                painter.rect(box_r, 12.0, Color32::from_rgba_unmultiplied(18, 21, 27, 225), egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(70, 78, 94, 140)));
                painter.text(box_r.left_top() + egui::vec2(12.0, 14.0), egui::Align2::LEFT_CENTER, "Wytężenie materiału", t::semibold(12.0), t::TEXT);
                let ln = self.preview_kg as f64 * fem::G;
                let s = self.auto_deform_scale(r, ln) * self.deform;
                painter.text(box_r.right_top() + egui::vec2(-12.0, 14.0), egui::Align2::RIGHT_CENTER, format!("ugięcia ×{s:.0}"), egui::FontId::proportional(11.0), t::TEXT_FAINT);
                let bar = egui::Rect::from_min_max(box_r.left_top() + egui::vec2(12.0, 28.0), egui::pos2(box_r.right() - 12.0, box_r.top() + 40.0));
                t::heat_legend(&painter, bar, heat);
                for (v, txt) in [(0.0, "0 %"), (0.5, "50 %"), (1.0, "100 % – pęka")] {
                    let x = bar.left() + bar.width() * v;
                    let align = if v == 0.0 { egui::Align2::LEFT_TOP } else if v == 1.0 { egui::Align2::RIGHT_TOP } else { egui::Align2::CENTER_TOP };
                    painter.text(egui::pos2(x, bar.bottom() + 5.0), align, txt, egui::FontId::proportional(10.5), t::TEXT_DIM);
                }
                let sw = egui::Rect::from_min_size(egui::pos2(bar.left(), bar.bottom() + 22.0), egui::vec2(10.0, 10.0));
                let c = heat(2.0);
                painter.rect_filled(sw, 2.0, Color32::from_rgb((c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8));
                painter.text(egui::pos2(sw.right() + 6.0, sw.center().y), egui::Align2::LEFT_CENTER, "ponad 100 % – zniszczony", egui::FontId::proportional(10.5), t::TEXT_DIM);
            }
        }
        // postęp obliczeń
        if let Some(job) = &self.job {
            let p = job.progress.lock().unwrap().clone();
            let r = egui::Rect::from_center_size(rect.center_top() + egui::vec2(0.0, 92.0), egui::vec2(340.0, 54.0));
            painter.rect(r, 12.0, Color32::from_rgba_unmultiplied(18, 21, 27, 235), egui::Stroke::new(1.0, t::alpha(t::ACCENT, 0.5)));
            painter.text(r.left_top() + egui::vec2(14.0, 17.0), egui::Align2::LEFT_CENTER, "Obliczanie…", t::semibold(13.0), t::TEXT);
            painter.text(r.right_top() + egui::vec2(-14.0, 17.0), egui::Align2::RIGHT_CENTER, &p.stage, egui::FontId::proportional(11.0), t::TEXT_FAINT);
            let bar = egui::Rect::from_min_max(r.left_bottom() + egui::vec2(14.0, -18.0), r.right_bottom() + egui::vec2(-14.0, -12.0));
            painter.rect_filled(bar, 3.0, Color32::from_rgb(40, 45, 55));
            painter.rect_filled(egui::Rect::from_min_max(bar.min, egui::pos2(bar.left() + bar.width() * p.frac.clamp(0.02, 1.0), bar.bottom())), 3.0, t::ACCENT);
        }
        // baner pęknięcia
        if let (Some(r), Some(tm)) = (&self.shown(), brk_t) {
            if self.show_results {
                let kg = r.fail_load_n.unwrap_or(0.0) / fem::G;
                let a = (tm * 3.0).min(1.0);
                let before = self.level_before(self.view) as f64;
                let txt = if r.self_weight_fail {
                    "PĘKA POD WŁASNYM CIĘŻAREM".to_string()
                } else if self.view == 0 {
                    format!("PĘKNIĘCIE przy {}", fmt_kg(kg))
                } else if kg <= before * 1.001 {
                    format!("PĘKNIĘCIE {} – LAWINOWO", self.view + 1)
                } else {
                    format!("PĘKNIĘCIE {} przy {}", self.view + 1, fmt_kg(kg))
                };
                let galley = painter.layout_no_wrap(txt, t::bold(26.0), t::alpha(Color32::WHITE, a));
                let size = galley.size() + egui::vec2(76.0, 26.0);
                let scale = 1.0 + 0.25 * (1.0 - a);
                let bg = egui::Rect::from_center_size(rect.center_top() + egui::vec2(0.0, 92.0), size * scale);
                painter.rect(bg, 14.0, Color32::from_rgba_unmultiplied(120, 24, 24, (a * 230.0) as u8), egui::Stroke::new(1.5, t::alpha(t::RED, a)));
                t::paint_icon(&painter, egui::Rect::from_center_size(egui::pos2(bg.left() + 30.0, bg.center().y), egui::vec2(24.0, 24.0)), Icon::Crack, t::alpha(Color32::WHITE, a));
                painter.galley(egui::pos2(bg.left() + 52.0, bg.center().y - galley.size().y / 2.0), galley, Color32::WHITE);
            }
        }
        self.toolbar(ui.ctx(), rect);
        self.cam = saved_cam;
        if self.tool != Tool::Select {
            ui.output_mut(|o| o.cursor_icon = egui::CursorIcon::Crosshair);
        }
    }

    fn click(&mut self, hit: Option<(usize, Vec3, Vec3)>) {
        match self.tool {
            Tool::Select => {
                self.selected = hit.map(|h| h.0);
            }
            Tool::Filament => {
                if let Some((i, p, n)) = hit {
                    self.add_patch(i, p, n);
                }
            }
            Tool::AddLoad => {
                if let Some((i, p, n)) = hit {
                    let at = Anchor::new(&self.parts[i], p, n);
                    self.loads.push(Load { at, dir: LoadDir::Gravity, kg: 1.0, radius: (self.scene_size() * 0.04).clamp(2.0, 15.0) });
                    self.tool = Tool::Select;
                    self.changed();
                }
            }
            Tool::NewSupport(mode) => {
                if let Some((_, p, n)) = hit {
                    let n = snap_axis(n);
                    self.supports.push(Support { floor: false, point: p, normal: n, mode, screws: vec![], depth: 8.0, contact_rest: true });
                    self.tool = if mode == SupportMode::Screws { Tool::WallScrew(self.supports.len() - 1) } else { Tool::Select };
                    self.changed();
                }
            }
            Tool::WallScrew(si) => {
                let Some(sup) = self.supports.get(si).cloned() else { return };
                let a = sup.normal;
                // punkt kliknięcia: model albo (przez otwór) płaszczyzna ściany
                let p = match hit {
                    Some((_, p, _)) => Some(p),
                    None => {
                        let (o, d) = self.last_ray;
                        let den = d.dot(a);
                        (den.abs() > 1e-6).then(|| o + d * ((sup.point - o).dot(a) / den)).filter(|_| !self.parts.is_empty())
                    }
                };
                let Some(p) = p else { return };
                if let Some(h) = self.find_hole(p, a) {
                    let at = Anchor::new(&self.parts[h.part], h.center, -a);
                    let shank = h.radius * 0.9;
                    self.supports[si].screws.push(WallScrew { at, shank, head: (h.radius * 1.9).max(shank + 1.5), in_hole: true });
                    self.status = format!("Wkręt dopasowany do otworu Ø {:.1} mm", h.radius * 2.0);
                    self.changed();
                } else if let Some((i, p, n)) = hit {
                    let at = Anchor::new(&self.parts[i], p, n);
                    self.supports[si].screws.push(WallScrew { at, shank: 2.0, head: 4.0, in_hole: false });
                    self.changed();
                }
            }
            Tool::PartScrew => {
                if let Some((i, p, n)) = hit {
                    let a = -n;
                    if let Some(h) = self.find_hole(p, a) {
                        let start = h.center + a * h.rim_depth;
                        let depth = if h.seed_depth.is_finite() { h.seed_depth - h.rim_depth } else { 10.0 };
                        let at = Anchor::new(&self.parts[h.part], start, -a);
                        let shank = h.radius * 0.9;
                        self.part_screws.push(PartScrew {
                            at,
                            shank,
                            head: (h.radius * 1.9).max(shank + 1.5),
                            length: depth + 15.0,
                            in_hole: true,
                        });
                        self.status = format!("Wkręt dopasowany do otworu Ø {:.1} mm (głębokość otworu {:.1} mm)", h.radius * 2.0, depth);
                    } else {
                        let at = Anchor::new(&self.parts[i], p, n);
                        self.part_screws.push(PartScrew { at, shank: 2.0, head: 4.0, length: 20.0, in_hole: false });
                    }
                    self.changed();
                }
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame += 1;
        self.poll_job(ctx);
        self.debug_screenshot(ctx);

        let dropped: Vec<_> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        for p in dropped {
            self.import_file(&p);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.tool = Tool::Select;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Delete)) && ctx.memory(|m| m.focused().is_none()) {
            if let Some(i) = self.selected {
                self.delete_part(i);
            }
        }

        egui::TopBottomPanel::top("top")
            .frame(egui::Frame::none().fill(t::BG).inner_margin(egui::Margin::symmetric(14.0, 8.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::hover());
                    t::logo(ui.painter(), r.center(), 28.0);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(RichText::new("StressForge").font(t::bold(16.0)).color(t::TEXT));
                        ui.label(RichText::new("test wytrzymałości modeli 3D").size(11.0).color(t::TEXT_FAINT));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if t::tool_button(ui, Icon::Target, "Wyśrodkuj widok", false).clicked() {
                            self.frame_camera();
                        }
                        if self.result.is_some() {
                            let mut v = self.show_results;
                            ui.allocate_ui(egui::vec2(220.0, 28.0), |ui| {
                                if t::segmented(ui, &mut v, &[(false, "Model"), (true, "Naprężenia")]) {
                                    self.show_results = v;
                                }
                            });
                        }
                    });
                });
            });

        egui::TopBottomPanel::bottom("status")
            .frame(egui::Frame::none().fill(t::BG).inner_margin(egui::Margin::symmetric(14.0, 5.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let col = if self.job.is_some() { t::ACCENT } else if self.error.is_some() { t::RED } else { t::GREEN };
                    let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 16.0), egui::Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.0, col);
                    ui.label(RichText::new(if self.status.is_empty() { "Gotowy" } else { &self.status }).size(12.0).color(t::TEXT_DIM));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new("LPM obrót · PPM przesuw · kółko zoom · Shift/Ctrl+przeciąganie przesuwa część · Esc anuluj")
                                .size(11.5)
                                .color(t::TEXT_FAINT),
                        );
                    });
                });
            });

        let side = egui::Frame::none().fill(t::PANEL).inner_margin(egui::Margin::same(10.0));
        egui::SidePanel::left("left").resizable(true).default_width(370.0).min_width(320.0).max_width(520.0).frame(side).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                t::section(ui, 1, Icon::Parts, "Części", "modele, położenie, materiał", |ui| self.ui_parts(ui));
                t::section(ui, 2, Icon::Link, "Połączenia", "klej, styk, wkręty między częściami", |ui| self.ui_joints(ui));
                t::section(ui, 3, Icon::Wall, "Mocowanie", "podłoga, ściana, wkręty", |ui| self.ui_supports(ui));
                t::section(ui, 4, Icon::Weight, "Obciążenia", "ciężary, siły i grawitacja", |ui| self.ui_loads(ui));
            });
        });

        egui::SidePanel::right("right").resizable(true).default_width(340.0).min_width(300.0).max_width(480.0).frame(side).show(ctx, |ui| {
            let mut area = egui::ScrollArea::vertical();
            if let Some(y) = self.shot.as_ref().and_then(|_| std::env::var("SF_SCROLL").ok()?.parse::<f32>().ok()) {
                area = area.vertical_scroll_offset(y);
            }
            area.show(ui, |ui| {
                t::section(ui, 5, Icon::Bolt, "Test", "symulacja wytrzymałości", |ui| self.ui_sim(ui));
                t::section(ui, 6, Icon::Heat, "Wyniki", "kiedy pęknie i gdzie", |ui| self.ui_results(ui));
                t::section(ui, 7, Icon::Chain, "Po pęknięciu", "co dzieje się dalej", |ui| self.ui_chain(ui));
                t::section(ui, 8, Icon::Spool, "Wzmocnienie", "dodaj filament tam, gdzie pęka", |ui| self.ui_fix(ui));
                t::section(ui, 9, Icon::Lattice, "Odchudzanie", "mniej filamentu, ta sama siła", |ui| self.ui_slim(ui));
                t::section(ui, 10, Icon::Layers, "Porównanie materiałów", "ile wytrzyma z innego materiału", |ui| self.ui_compare(ui));
            });
        });

        egui::CentralPanel::default().frame(egui::Frame::none().fill(t::BG)).show(ctx, |ui| self.viewport(ui));
    }
}

impl App {
    /// Tryb diagnostyczny (SF_SHOT=plik.ppm): zapisuje zrzut okna, gdy wyniki są gotowe.
    fn debug_screenshot(&mut self, ctx: &egui::Context) {
        let Some((path, mut n)) = self.shot.clone() else { return };
        ctx.request_repaint();
        let ready = if std::env::var("SF_SLIM").is_ok() {
            self.slim_summary.is_some() && self.job.is_none()
        } else if std::env::var("SF_CHAIN").is_ok() {
            self.chain_end.is_some()
        } else if std::env::var("SF_FIX").is_ok() {
            self.result.is_some() && self.auto_fix.is_none() && self.job.is_none()
        } else {
            self.result.is_some() || std::env::var("SF_AUTORUN").is_err()
        };
        if ready {
            n += 1;
            if std::env::var("SF_MODELVIEW").is_ok() {
                self.show_results = false;
            }
        }
        let stage: usize = std::env::var("SF_ANIM_STAGE").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let anim_at: Option<f64> = std::env::var("SF_ANIM").ok().and_then(|v| v.parse().ok());
        match anim_at {
            Some(at) => {
                if n == 5 {
                    self.chain_play = std::env::var("SF_CHAIN").is_ok();
                    self.start_anim(self.now);
                }
                if self.view >= stage && self.broken.map_or(false, |b| self.now - b >= at) && n < 100_000 {
                    n = 100_000;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
                }
            }
            None => {
                if n == 20 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
                }
            }
        }
        self.shot = Some((path.clone(), n));
        ctx.input(|i| {
            for e in &i.raw.events {
                if let egui::Event::Screenshot { image, .. } = e {
                    let mut out = format!("P6\n{} {}\n255\n", image.size[0], image.size[1]).into_bytes();
                    for p in &image.pixels {
                        out.extend_from_slice(&[p.r(), p.g(), p.b()]);
                    }
                    let _ = std::fs::write(&path, out);
                    std::process::exit(0);
                }
            }
        });
    }
}

/// Szuka otworu wokół punktu `p` patrząc wzdłuż osi `a` (kierunek wkręcania).
/// Zwraca środek i promień otworu, jeśli kliknięto w jego wnętrze (lub przez nie).
fn find_hole(parts: &[Part], scene_size: f32, p: Vec3, a: Vec3) -> Option<Hole> {
    let a = a.normalize_or_zero();

    let (u, v) = a.any_orthonormal_pair();
    let r = (scene_size * 0.25).clamp(6.0, 25.0);
    let half = 48i32;
    let step = r / half as f32;
    let big = scene_size * 3.0;
    // trójkąty w pobliżu osi
    let mut tris: Vec<(usize, Vec3, Vec3, Vec3)> = Vec::new();
    for (pi, part) in parts.iter().enumerate() {
        for t in 0..part.world.tris.len() {
            let (x, y, z) = part.world.tri(t);
            let (mut mn, mut mx) = (glam::Vec2::splat(f32::INFINITY), glam::Vec2::splat(f32::NEG_INFINITY));
            for q in [x, y, z] {
                let d = q - p;
                let c = glam::Vec2::new(d.dot(u), d.dot(v));
                mn = mn.min(c);
                mx = mx.max(c);
            }
            if mx.x >= -r && mn.x <= r && mx.y >= -r && mn.y <= r {
                tris.push((pi, x, y, z));
            }
        }
    }
    if tris.is_empty() {
        return None;
    }
    let n = (2 * half + 1) as usize;
    let mut depth = vec![f32::INFINITY; n * n];
    let mut hit_part = vec![usize::MAX; n * n];
    for gy in 0..n {
        for gx in 0..n {
            let (x, y) = ((gx as i32 - half) as f32 * step, (gy as i32 - half) as f32 * step);
            let o = p + u * x + v * y - a * big;
            for &(pi, ta, tb, tc) in &tris {
                if let Some(t) = crate::mesh::ray_tri(o, a, ta, tb, tc) {
                    let d = t - big;
                    if d < depth[gy * n + gx] {
                        depth[gy * n + gx] = d;
                        hit_part[gy * n + gx] = pi;
                    }
                }
            }
        }
    }
    // ziarno: najgłębsza komórka w promieniu 1 mm od kliknięcia
    let c = half as usize;
    let reach = (1.0 / step).ceil() as usize;
    let mut seed = c * n + c;
    for gy in c - reach..=c + reach {
        for gx in c - reach..=c + reach {
            if depth[gy * n + gx] > depth[seed] {
                seed = gy * n + gx;
            }
        }
    }
    let ds = depth[seed];
    let is_hole = |i: usize| if ds.is_finite() { depth[i] >= ds - 0.5 } else { depth[i].is_infinite() };
    let mut inside = vec![false; n * n];
    let mut stack = vec![seed];
    inside[seed] = true;
    let (mut cnt, mut sx, mut sy) = (0usize, 0.0f32, 0.0f32);
    let mut rim: Vec<usize> = Vec::new();
    while let Some(i) = stack.pop() {
        let (gx, gy) = (i % n, i / n);
        if gx == 0 || gy == 0 || gx == n - 1 || gy == n - 1 {
            return None; // obszar nie jest zamknięty – to nie otwór
        }
        cnt += 1;
        sx += (gx as i32 - half) as f32 * step;
        sy += (gy as i32 - half) as f32 * step;
        for j in [i - 1, i + 1, i - n, i + n] {
            if inside[j] {
                continue;
            }
            if is_hole(j) {
                inside[j] = true;
                stack.push(j);
            } else {
                rim.push(j);
            }
        }
    }
    let area = cnt as f32 * step * step;
    let radius = (area / std::f32::consts::PI).sqrt();
    if radius < 0.6 || rim.is_empty() {
        return None;
    }
    let mut rd: Vec<f32> = rim.iter().map(|&i| depth[i]).filter(|d| d.is_finite()).collect();
    if rd.is_empty() {
        return None;
    }
    rd.sort_by(|a, b| a.total_cmp(b));
    let rim_depth = rd[rd.len() / 2];
    let mut votes = std::collections::HashMap::new();
    for &i in &rim {
        if hit_part[i] != usize::MAX {
            *votes.entry(hit_part[i]).or_insert(0) += 1;
        }
    }
    let part = *votes.iter().max_by_key(|e| *e.1)?.0;
    Some(Hole {
        center: p + u * (sx / cnt as f32) + v * (sy / cnt as f32),
        radius,
        part,
        rim_depth,
        seed_depth: ds,
    })
}

#[cfg(test)]
mod hole_tests {
    use super::*;

    fn plate_with_hole() -> Vec<Part> {
        let mut m = TriMesh::cuboid_minmax(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(-3.0, 20.0, 5.0));
        m.append(&TriMesh::cuboid_minmax(Vec3::new(3.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 5.0)));
        m.append(&TriMesh::cuboid_minmax(Vec3::new(-3.0, -20.0, 0.0), Vec3::new(3.0, -3.0, 5.0)));
        m.append(&TriMesh::cuboid_minmax(Vec3::new(-3.0, 3.0, 0.0), Vec3::new(3.0, 20.0, 5.0)));
        vec![Part::new(0, "płytka".into(), Shape::Mesh, m)]
    }

    #[test]
    fn snaps_to_hole() {
        let parts = plate_with_hole();
        let a = -Vec3::Z; // wkręcanie w ścianę za płytką (z = 0)
        // kliknięcie przez otwór w ścianę
        let h = find_hole(&parts, 40.0, Vec3::new(1.0, -1.0, 0.0), a).expect("otwór");
        println!("przez otwór: środek {:?}, r {}", h.center, h.radius);
        assert!(h.center.truncate().length() < 0.4 && (h.radius - 3.39).abs() < 0.3);
        assert!(h.seed_depth.is_infinite());
        // kliknięcie w ściankę otworu
        let h = find_hole(&parts, 40.0, Vec3::new(3.0, 1.0, 2.5), a).expect("otwór (ścianka)");
        assert!(h.center.truncate().length() < 0.4);
        // lity materiał – brak otworu
        assert!(find_hole(&parts, 40.0, Vec3::new(10.0, 10.0, 5.0), a).is_none());
    }

    #[test]
    fn snaps_to_hole_over_other_part() {
        // płytka z otworem leży na podstawie; klik w dno otworu (powierzchnia podstawy)
        let mut parts = plate_with_hole();
        let base = TriMesh::cuboid_minmax(Vec3::new(-20.0, -20.0, -10.0), Vec3::new(20.0, 20.0, 0.0));
        parts.push(Part::new(1, "podstawa".into(), Shape::Mesh, base));
        let a = -Vec3::Z;
        let h = find_hole(&parts, 40.0, Vec3::new(0.5, 0.5, 0.0), a).expect("otwór nad podstawą");
        println!("nad podstawą: {:?} r {} rim {} dno {}", h.center, h.radius, h.rim_depth, h.seed_depth);
        assert_eq!(h.part, 0);
        assert!((h.seed_depth - h.rim_depth - 5.0).abs() < 0.3);
    }
}

fn diameter(ui: &mut egui::Ui, label: &str, radius: &mut f32, range: std::ops::RangeInclusive<f32>) -> bool {
    ui.label(RichText::new(label).color(t::TEXT_DIM));
    let mut d = *radius * 2.0;
    let ch = ui.add(egui::DragValue::new(&mut d).speed(0.1).range(range).suffix(" mm")).changed();
    if ch {
        *radius = d / 2.0;
    }
    ch
}

fn fmt_kg(kg: f64) -> String {
    if kg >= 1000.0 {
        format!("{:.2} t", kg / 1000.0)
    } else if kg >= 10.0 {
        format!("{kg:.0} kg")
    } else if kg >= 1.0 {
        format!("{kg:.1} kg")
    } else {
        format!("{:.0} g", kg * 1000.0)
    }
}

fn nice_step(x: f32) -> f32 {
    let p = 10f32.powf(x.max(1e-3).log10().floor());
    for m in [1.0, 2.0, 5.0, 10.0] {
        if p * m >= x {
            return p * m;
        }
    }
    p * 10.0
}

/// Mapa kolorów wytężenia: 0 niebieski → 0.5 zielony → 0.8 żółty → 1 czerwony → >1 fiolet.
fn heat(u: f32) -> [f32; 4] {
    let stops: [(f32, [f32; 3]); 6] = [
        (0.0, [0.15, 0.3, 0.85]),
        (0.3, [0.1, 0.7, 0.9]),
        (0.5, [0.2, 0.8, 0.3]),
        (0.75, [0.95, 0.85, 0.15]),
        (1.0, [0.95, 0.15, 0.1]),
        (1.0001, [0.85, 0.1, 0.75]),
    ];
    if u >= 1.0 {
        let c = stops[5].1;
        return [c[0], c[1], c[2], 1.0];
    }
    for w in stops.windows(2) {
        let (a, ca) = w[0];
        let (b, cb) = w[1];
        if u <= b {
            let t = ((u - a) / (b - a)).clamp(0.0, 1.0);
            return [ca[0] + (cb[0] - ca[0]) * t, ca[1] + (cb[1] - ca[1]) * t, ca[2] + (cb[2] - ca[2]) * t, 1.0];
        }
    }
    [0.95, 0.15, 0.1, 1.0]
}

fn fail_kg(r: &SimResult) -> f64 {
    r.fail_load_n.map_or(f64::INFINITY, |f| f / fem::G)
}
