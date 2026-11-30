//! Opis sceny: części, materiały, połączenia, mocowania, obciążenia.

use crate::fem::{PairKind, SupportMode};
use crate::mesh::TriMesh;
use glam::{EulerRot, Mat4, Quat, Vec3};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq)]
pub struct Material {
    pub name: &'static str,
    pub group: &'static str,
    pub e: f32,        // MPa
    pub nu: f32,
    pub strength: f32, // MPa
    pub density: f32,  // g/cm³
    /// Druk FDM: ma wypełnienie i warstwy.
    pub printed: bool,
}

const fn m(group: &'static str, name: &'static str, e: f32, nu: f32, strength: f32, density: f32, printed: bool) -> Material {
    Material { name, group, e, nu, strength, density, printed }
}

const FDM: &str = "Druk 3D (FDM)";
const RESIN: &str = "Druk żywiczny (SLA)";
const PLASTIC: &str = "Tworzywa lite";
const METAL: &str = "Metale";
const WOOD: &str = "Drewno";

/// Wartości orientacyjne (wytrzymałość wydruku w płaszczyźnie warstwy, metale – granica plastyczności).
pub const MATERIALS: &[Material] = &[
    m(FDM, "PLA", 3500.0, 0.36, 50.0, 1.24, true),
    m(FDM, "PLA+ / Tough PLA", 3300.0, 0.36, 55.0, 1.23, true),
    m(FDM, "PLA-CF (z włóknem węglowym)", 5500.0, 0.35, 45.0, 1.29, true),
    m(FDM, "PETG", 2100.0, 0.38, 45.0, 1.27, true),
    m(FDM, "PETG-CF", 4000.0, 0.37, 50.0, 1.30, true),
    m(FDM, "ABS", 2200.0, 0.35, 35.0, 1.04, true),
    m(FDM, "ASA", 2000.0, 0.35, 40.0, 1.07, true),
    m(FDM, "HIPS", 1900.0, 0.36, 26.0, 1.04, true),
    m(FDM, "PC (poliwęglan)", 2300.0, 0.37, 60.0, 1.20, true),
    m(FDM, "PC-ABS", 2100.0, 0.36, 45.0, 1.13, true),
    m(FDM, "Nylon PA6", 2000.0, 0.39, 60.0, 1.13, true),
    m(FDM, "Nylon PA12", 1600.0, 0.39, 45.0, 1.01, true),
    m(FDM, "PA-CF (nylon z włóknem)", 6000.0, 0.36, 80.0, 1.15, true),
    m(FDM, "PP (polipropylen)", 1300.0, 0.42, 25.0, 0.90, true),
    m(FDM, "TPU 95A (elastyczny)", 26.0, 0.45, 25.0, 1.21, true),
    m(FDM, "TPU 85A (miękki)", 12.0, 0.47, 20.0, 1.20, true),
    m(FDM, "PEEK", 3600.0, 0.38, 90.0, 1.30, true),
    m(RESIN, "Żywica standardowa", 2400.0, 0.38, 50.0, 1.18, false),
    m(RESIN, "Żywica wytrzymała (ABS-like)", 1800.0, 0.38, 40.0, 1.15, false),
    m(RESIN, "Żywica inżynieryjna (sztywna)", 4000.0, 0.36, 65.0, 1.25, false),
    m(PLASTIC, "PMMA (pleksi)", 3200.0, 0.37, 65.0, 1.19, false),
    m(PLASTIC, "POM (Delrin)", 2900.0, 0.35, 65.0, 1.41, false),
    m(PLASTIC, "HDPE", 1000.0, 0.42, 25.0, 0.95, false),
    m(METAL, "Aluminium 6061-T6", 69000.0, 0.33, 240.0, 2.70, false),
    m(METAL, "Aluminium 7075-T6", 71700.0, 0.33, 480.0, 2.81, false),
    m(METAL, "Stal S235", 210000.0, 0.30, 235.0, 7.85, false),
    m(METAL, "Stal S355", 210000.0, 0.30, 355.0, 7.85, false),
    m(METAL, "Stal nierdzewna 304", 193000.0, 0.29, 215.0, 8.00, false),
    m(METAL, "Mosiądz CuZn37", 110000.0, 0.34, 200.0, 8.44, false),
    m(METAL, "Tytan Ti-6Al-4V", 114000.0, 0.34, 880.0, 4.43, false),
    m(WOOD, "Sosna", 10000.0, 0.35, 40.0, 0.50, false),
    m(WOOD, "Dąb", 12000.0, 0.35, 60.0, 0.75, false),
    m(WOOD, "Sklejka brzozowa", 9000.0, 0.35, 40.0, 0.68, false),
    m(WOOD, "MDF", 3500.0, 0.30, 18.0, 0.75, false),
];

/// Indeks „materiału własnego” (parametry w `Part::custom`).
pub const CUSTOM: usize = MATERIALS.len();

/// Kierunek warstw wydruku w układzie części (oś, wzdłuż której rośnie wydruk).
#[derive(Clone, Copy, PartialEq)]
pub enum Layers {
    Off,
    X,
    Y,
    Z,
}

impl Layers {
    pub fn axis(self) -> Option<Vec3> {
        match self {
            Layers::Off => None,
            Layers::X => Some(Vec3::X),
            Layers::Y => Some(Vec3::Y),
            Layers::Z => Some(Vec3::Z),
        }
    }
}

#[derive(Clone, PartialEq)]
pub enum Shape {
    Mesh,
    Cuboid(Vec3),
    Cylinder { r: f32, h: f32 },
}

pub struct Part {
    pub id: u32,
    pub name: String,
    pub shape: Shape,
    pub local: Arc<TriMesh>,
    pub pos: Vec3,
    pub rot: Vec3,
    pub scale: f32,
    pub material: usize,
    pub infill: f32,
    pub color: [f32; 3],
    pub world: Arc<TriMesh>,
    pub version: u64,
    /// Dodany filament (wzmocnienia) w układzie części – kolejne kroki, ostatni można cofnąć.
    pub extra: Vec<Arc<TriMesh>>,
    /// Liczba trójkątów bryły bazowej w `world` (dalej są wzmocnienia).
    pub base_tris: usize,
    pub layers: Layers,
    /// Wytrzymałość między warstwami jako ułamek wytrzymałości materiału.
    pub layer_factor: f32,
    pub custom: Material,
}

const COLORS: [[f32; 3]; 6] = [
    [0.62, 0.70, 0.80],
    [0.80, 0.68, 0.52],
    [0.60, 0.78, 0.62],
    [0.78, 0.62, 0.74],
    [0.85, 0.80, 0.55],
    [0.58, 0.76, 0.80],
];

impl Part {
    pub fn new(id: u32, name: String, shape: Shape, mesh: TriMesh) -> Part {
        let (mn, mx) = mesh.bbox();
        let center = (mn + mx) * 0.5;
        let local = mesh.centered();
        let mut p = Part {
            id,
            name,
            shape,
            local: Arc::new(local),
            pos: center,
            rot: Vec3::ZERO,
            scale: 1.0,
            material: 0,
            infill: 1.0,
            color: COLORS[id as usize % COLORS.len()],
            world: Arc::new(TriMesh::default()),
            version: 0,
            extra: Vec::new(),
            base_tris: 0,
            layers: Layers::Off,
            layer_factor: 0.6,
            custom: m("Własny", "Własny materiał", 3000.0, 0.36, 40.0, 1.20, true),
        };
        p.update();
        p
    }

    pub fn matrix(&self) -> Mat4 {
        let q = Quat::from_euler(
            EulerRot::XYZ,
            self.rot.x.to_radians(),
            self.rot.y.to_radians(),
            self.rot.z.to_radians(),
        );
        Mat4::from_scale_rotation_translation(Vec3::splat(self.scale), q, self.pos)
    }

    /// Przelicza siatkę w układzie świata (po zmianie położenia/kształtu).
    pub fn update(&mut self) {
        match &self.shape {
            Shape::Cuboid(s) => self.local = Arc::new(TriMesh::cuboid(*s)),
            Shape::Cylinder { r, h } => self.local = Arc::new(TriMesh::cylinder(*r, *h, 40)),
            Shape::Mesh => {}
        }
        let mut all = (*self.local).clone();
        self.base_tris = all.tris.len();
        for e in &self.extra {
            all.append(e);
        }
        self.world = Arc::new(all.transformed(&self.matrix()));
        self.version += 1;
    }

    pub fn mat(&self) -> Material {
        MATERIALS.get(self.material).copied().unwrap_or(self.custom)
    }

    /// Siatka w układzie świata zamieniona na układ części.
    pub fn to_local(&self, world: &TriMesh) -> TriMesh {
        world.transformed(&self.matrix().inverse())
    }

    /// Normalna warstw wydruku w układzie świata (tylko dla wydruków FDM).
    pub fn layer_normal(&self) -> Option<Vec3> {
        if !self.mat().printed {
            return None;
        }
        let a = self.layers.axis()?;
        Some(self.matrix().transform_vector3(a).normalize_or_zero())
    }

    /// Mnożnik sztywności/wytrzymałości dla wypełnienia wydruku (przybliżenie).
    pub fn infill_factor(&self) -> f32 {
        infill_factor(&self.mat(), self.infill)
    }
}

pub fn infill_factor(m: &Material, infill: f32) -> f32 {
    if m.printed {
        0.3 + 0.7 * infill
    } else {
        1.0
    }
}

#[derive(Clone)]
pub struct Joint {
    pub a: u32,
    pub b: u32,
    pub kind: PairKind,
}

/// Punkt przypięty do części (współrzędne lokalne części).
#[derive(Clone, Copy)]
pub struct Anchor {
    pub part: u32,
    pub lp: Vec3,
    pub ln: Vec3,
}

impl Anchor {
    pub fn new(p: &Part, world_point: Vec3, world_normal: Vec3) -> Anchor {
        let inv = p.matrix().inverse();
        Anchor {
            part: p.id,
            lp: inv.transform_point3(world_point),
            ln: inv.transform_vector3(world_normal).normalize_or_zero(),
        }
    }

    pub fn world(&self, parts: &[Part]) -> Option<(Vec3, Vec3)> {
        let p = parts.iter().find(|p| p.id == self.part)?;
        let m = p.matrix();
        Some((m.transform_point3(self.lp), m.transform_vector3(self.ln).normalize_or_zero()))
    }
}

#[derive(Clone)]
pub struct PartScrew {
    pub at: Anchor,
    /// Promień trzpienia (gwintu).
    pub shank: f32,
    /// Promień łba – obszar docisku/połączenia.
    pub head: f32,
    pub length: f32,
    pub in_hole: bool,
}

#[derive(Clone)]
pub struct WallScrew {
    pub at: Anchor,
    pub shank: f32,
    pub head: f32,
    pub in_hole: bool,
}

#[derive(Clone)]
pub struct Support {
    pub floor: bool,
    pub point: Vec3,
    pub normal: Vec3,
    pub mode: SupportMode,
    pub screws: Vec<WallScrew>,
    pub depth: f32,
    pub contact_rest: bool,
}

impl Support {
    pub fn label(&self) -> String {
        let place = if self.floor {
            "Podłoga".to_string()
        } else if self.normal.y < -0.7 {
            "Podłoże".into()
        } else if self.normal.y > 0.7 {
            "Sufit".into()
        } else {
            "Ściana".into()
        };
        let how = match self.mode {
            SupportMode::Contact => "leży / opiera się",
            SupportMode::Glue => "klej",
            SupportMode::Screws => "wkręty",
        };
        format!("{place} – {how}")
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum LoadDir {
    Gravity,
    Push,
    Pull,
    Xp,
    Xn,
    Yp,
    Yn,
    Zp,
    Zn,
}

impl LoadDir {
    pub const ALL: [LoadDir; 9] = [
        LoadDir::Gravity,
        LoadDir::Push,
        LoadDir::Pull,
        LoadDir::Yn,
        LoadDir::Yp,
        LoadDir::Xp,
        LoadDir::Xn,
        LoadDir::Zp,
        LoadDir::Zn,
    ];
    pub fn name(self) -> &'static str {
        match self {
            LoadDir::Gravity => "Jak grawitacja (ciężar)",
            LoadDir::Push => "Dociskanie do powierzchni",
            LoadDir::Pull => "Ciągnięcie od powierzchni",
            LoadDir::Xp => "+X (w prawo)",
            LoadDir::Xn => "−X (w lewo)",
            LoadDir::Yp => "+Y (w górę)",
            LoadDir::Yn => "−Y (w dół)",
            LoadDir::Zp => "+Z (do przodu)",
            LoadDir::Zn => "−Z (do tyłu)",
        }
    }
}

#[derive(Clone)]
pub struct Load {
    pub at: Anchor,
    pub dir: LoadDir,
    pub kg: f32,
    pub radius: f32,
}

impl Load {
    pub fn vector(&self, gravity: Vec3, normal: Vec3) -> Vec3 {
        match self.dir {
            LoadDir::Gravity => gravity,
            LoadDir::Push => -normal,
            LoadDir::Pull => normal,
            LoadDir::Xp => Vec3::X,
            LoadDir::Xn => -Vec3::X,
            LoadDir::Yp => Vec3::Y,
            LoadDir::Yn => -Vec3::Y,
            LoadDir::Zp => Vec3::Z,
            LoadDir::Zn => -Vec3::Z,
        }
        .normalize_or_zero()
    }
}

pub const GRAVITY_DIRS: [(&str, Vec3); 6] = [
    ("−Y (w dół, normalnie)", Vec3::NEG_Y),
    ("+Y (w górę)", Vec3::Y),
    ("+X", Vec3::X),
    ("−X", Vec3::NEG_X),
    ("+Z", Vec3::Z),
    ("−Z", Vec3::NEG_Z),
];

/// Przyciąga normalną do osi, jeśli jest prawie równoległa.
pub fn snap_axis(n: Vec3) -> Vec3 {
    let a = n.abs();
    let m = a.max_element();
    if m > 0.985 {
        if a.x == m {
            Vec3::X * n.x.signum()
        } else if a.y == m {
            Vec3::Y * n.y.signum()
        } else {
            Vec3::Z * n.z.signum()
        }
    } else {
        n.normalize_or_zero()
    }
}
