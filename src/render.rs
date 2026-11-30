//! Prosty renderer OpenGL (glow) rysowany wewnątrz okna egui + kamera orbitalna.

use eframe::egui;
use eframe::glow::{self, HasContext};
use glam::{Mat4, Vec3, Vec4};
use std::collections::HashMap;
use std::sync::Arc;

// ------------------------------------------------------------------ geometria do rysowania

/// Bufor wierzchołków: [x y z | nx ny nz | r g b a].
#[derive(Default)]
pub struct MeshBuf {
    pub data: Vec<f32>,
}

impl MeshBuf {
    pub fn vert(&mut self, p: Vec3, n: Vec3, c: [f32; 4]) {
        self.data.extend_from_slice(&[p.x, p.y, p.z, n.x, n.y, n.z, c[0], c[1], c[2], c[3]]);
    }

    pub fn tri(&mut self, a: Vec3, b: Vec3, c: Vec3, col: [f32; 4]) {
        let n = (b - a).cross(c - a).normalize_or_zero();
        self.vert(a, n, col);
        self.vert(b, n, col);
        self.vert(c, n, col);
    }

    pub fn quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, col: [f32; 4]) {
        self.tri(a, b, c, col);
        self.tri(a, c, d, col);
    }

    pub fn line(&mut self, a: Vec3, b: Vec3, col: [f32; 4]) {
        self.vert(a, Vec3::Y, col);
        self.vert(b, Vec3::Y, col);
    }

    pub fn cylinder(&mut self, a: Vec3, b: Vec3, r: f32, col: [f32; 4]) {
        self.cone(a, b, r, r, col);
    }

    pub fn cone(&mut self, a: Vec3, b: Vec3, ra: f32, rb: f32, col: [f32; 4]) {
        let axis = (b - a).normalize_or_zero();
        if axis == Vec3::ZERO {
            return;
        }
        let (u, v) = axis.any_orthonormal_pair();
        let segs = 16;
        for i in 0..segs {
            let a0 = i as f32 / segs as f32 * std::f32::consts::TAU;
            let a1 = (i + 1) as f32 / segs as f32 * std::f32::consts::TAU;
            let d0 = u * a0.cos() + v * a0.sin();
            let d1 = u * a1.cos() + v * a1.sin();
            let (p0, p1, p2, p3) = (a + d0 * ra, a + d1 * ra, b + d1 * rb, b + d0 * rb);
            self.vert(p0, d0, col);
            self.vert(p1, d1, col);
            self.vert(p2, d1, col);
            self.vert(p0, d0, col);
            self.vert(p2, d1, col);
            self.vert(p3, d0, col);
            if ra > 0.0 {
                self.vert(a, -axis, col);
                self.vert(p1, -axis, col);
                self.vert(p0, -axis, col);
            }
            if rb > 0.0 {
                self.vert(b, axis, col);
                self.vert(p3, axis, col);
                self.vert(p2, axis, col);
            }
        }
    }

    /// Sześcian obrócony o kąt wokół osi.
    pub fn cube(&mut self, c: Vec3, half: f32, rot: glam::Quat, col: [f32; 4]) {
        let p = |x: f32, y: f32, z: f32| c + rot * (Vec3::new(x, y, z) * half);
        let f = [
            [p(1., -1., -1.), p(1., 1., -1.), p(1., 1., 1.), p(1., -1., 1.)],
            [p(-1., -1., -1.), p(-1., -1., 1.), p(-1., 1., 1.), p(-1., 1., -1.)],
            [p(-1., 1., -1.), p(-1., 1., 1.), p(1., 1., 1.), p(1., 1., -1.)],
            [p(-1., -1., -1.), p(1., -1., -1.), p(1., -1., 1.), p(-1., -1., 1.)],
            [p(-1., -1., 1.), p(1., -1., 1.), p(1., 1., 1.), p(-1., 1., 1.)],
            [p(-1., -1., -1.), p(-1., 1., -1.), p(1., 1., -1.), p(1., -1., -1.)],
        ];
        for q in f {
            self.quad(q[0], q[1], q[2], q[3], col);
        }
    }

    /// Strzałka z grotem w punkcie `to`.
    pub fn arrow(&mut self, from: Vec3, to: Vec3, r: f32, col: [f32; 4]) {
        let d = to - from;
        let len = d.length();
        if len <= 0.0 {
            return;
        }
        let head = (r * 4.0).min(len * 0.5);
        let mid = to - d / len * head;
        self.cylinder(from, mid, r, col);
        self.cone(mid, to, r * 2.4, 0.0, col);
    }

    pub fn sphere(&mut self, c: Vec3, r: f32, col: [f32; 4]) {
        let (st, sl) = (10, 16);
        let p = |i: usize, j: usize| {
            let th = i as f32 / st as f32 * std::f32::consts::PI;
            let ph = j as f32 / sl as f32 * std::f32::consts::TAU;
            Vec3::new(th.sin() * ph.cos(), th.cos(), th.sin() * ph.sin())
        };
        for i in 0..st {
            for j in 0..sl {
                let (a, b, cc, d) = (p(i, j), p(i + 1, j), p(i + 1, j + 1), p(i, j + 1));
                for n in [a, b, cc, a, cc, d] {
                    self.vert(c + n * r, n, col);
                }
            }
        }
    }

    /// Kwadrat (płaszczyzna) o środku `c`, normalnej `n` i boku `size`.
    pub fn plane(&mut self, c: Vec3, n: Vec3, size: f32, col: [f32; 4]) {
        let (u, v) = n.any_orthonormal_pair();
        let s = size * 0.5;
        let (a, b, cc, d) = (c - u * s - v * s, c + u * s - v * s, c + u * s + v * s, c - u * s + v * s);
        self.quad(a, b, cc, d, col);
    }
}

#[derive(Clone)]
pub struct DrawItem {
    pub key: u64,
    pub version: u64,
    pub data: Arc<Vec<f32>>,
    pub lines: bool,
    pub transparent: bool,
    pub unlit: bool,
}

// ------------------------------------------------------------------ kamera

#[derive(Clone)]
pub struct Camera {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub dist: f32,
    pub fov: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Camera { target: Vec3::new(0.0, 30.0, 0.0), yaw: 0.8, pitch: 0.45, dist: 220.0, fov: 40f32.to_radians() }
    }
}

impl Camera {
    pub fn eye(&self) -> Vec3 {
        self.target
            + self.dist
                * Vec3::new(self.pitch.cos() * self.yaw.sin(), self.pitch.sin(), self.pitch.cos() * self.yaw.cos())
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let proj = Mat4::perspective_rh_gl(self.fov, aspect.max(0.01), self.dist * 0.01, self.dist * 50.0);
        proj * Mat4::look_at_rh(self.eye(), self.target, Vec3::Y)
    }

    pub fn ray(&self, rect: egui::Rect, p: egui::Pos2) -> (Vec3, Vec3) {
        let vp = self.view_proj(rect.aspect_ratio());
        let inv = vp.inverse();
        let x = (p.x - rect.left()) / rect.width() * 2.0 - 1.0;
        let y = 1.0 - (p.y - rect.top()) / rect.height() * 2.0;
        let a = inv * Vec4::new(x, y, -1.0, 1.0);
        let b = inv * Vec4::new(x, y, 1.0, 1.0);
        let a = a.truncate() / a.w;
        let b = b.truncate() / b.w;
        (a, (b - a).normalize())
    }

    pub fn project(&self, rect: egui::Rect, p: Vec3) -> Option<egui::Pos2> {
        let c = self.view_proj(rect.aspect_ratio()) * p.extend(1.0);
        if c.w <= 0.0 {
            return None;
        }
        let n = c.truncate() / c.w;
        Some(egui::pos2(
            rect.left() + (n.x + 1.0) * 0.5 * rect.width(),
            rect.top() + (1.0 - n.y) * 0.5 * rect.height(),
        ))
    }

    pub fn orbit(&mut self, d: egui::Vec2) {
        self.yaw -= d.x * 0.008;
        self.pitch = (self.pitch + d.y * 0.008).clamp(-1.55, 1.55);
    }

    pub fn pan(&mut self, d: egui::Vec2, rect: egui::Rect) {
        let fwd = (self.target - self.eye()).normalize();
        let right = fwd.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(fwd);
        let scale = 2.0 * self.dist * (self.fov * 0.5).tan() / rect.height();
        self.target += (-right * d.x + up * d.y) * scale;
    }

    pub fn zoom(&mut self, amount: f32) {
        self.dist = (self.dist * (-amount * 0.0015).exp()).clamp(1.0, 1e5);
    }
}

// ------------------------------------------------------------------ renderer

struct GpuMesh {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    count: i32,
    version: u64,
}

pub struct Renderer {
    program: glow::Program,
    u_vp: Option<glow::UniformLocation>,
    u_eye: Option<glow::UniformLocation>,
    u_unlit: Option<glow::UniformLocation>,
    meshes: HashMap<u64, GpuMesh>,
}

const VS: &str = r#"
in vec3 a_pos;
in vec3 a_nrm;
in vec4 a_col;
uniform mat4 u_vp;
out vec3 v_nrm;
out vec4 v_col;
out vec3 v_pos;
void main() {
    v_nrm = a_nrm;
    v_col = a_col;
    v_pos = a_pos;
    gl_Position = u_vp * vec4(a_pos, 1.0);
}
"#;

const FS: &str = r#"
in vec3 v_nrm;
in vec4 v_col;
in vec3 v_pos;
uniform vec3 u_eye;
uniform float u_unlit;
out vec4 o_col;
void main() {
    vec3 n = normalize(v_nrm);
    vec3 l = normalize(u_eye - v_pos);
    float d = abs(dot(n, l));
    float d2 = abs(dot(n, normalize(vec3(0.4, 1.0, 0.3))));
    float shade = 0.32 + 0.48 * d + 0.25 * d2;
    vec3 c = mix(v_col.rgb * shade, v_col.rgb, u_unlit);
    o_col = vec4(c * v_col.a, v_col.a);
}
"#;

impl Renderer {
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        let header = if gl.version().is_embedded {
            "#version 300 es\nprecision highp float;\n"
        } else {
            "#version 140\n"
        };
        unsafe {
            let program = gl.create_program()?;
            let mut shaders = Vec::new();
            for (ty, src) in [(glow::VERTEX_SHADER, VS), (glow::FRAGMENT_SHADER, FS)] {
                let s = gl.create_shader(ty)?;
                gl.shader_source(s, &format!("{header}{src}"));
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    return Err(gl.get_shader_info_log(s));
                }
                gl.attach_shader(program, s);
                shaders.push(s);
            }
            gl.bind_attrib_location(program, 0, "a_pos");
            gl.bind_attrib_location(program, 1, "a_nrm");
            gl.bind_attrib_location(program, 2, "a_col");
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            for s in shaders {
                gl.detach_shader(program, s);
                gl.delete_shader(s);
            }
            Ok(Renderer {
                u_vp: gl.get_uniform_location(program, "u_vp"),
                u_eye: gl.get_uniform_location(program, "u_eye"),
                u_unlit: gl.get_uniform_location(program, "u_unlit"),
                program,
                meshes: HashMap::new(),
            })
        }
    }

    fn sync(&mut self, gl: &glow::Context, items: &[DrawItem]) {
        unsafe {
            let keys: std::collections::HashSet<u64> = items.iter().map(|i| i.key).collect();
            self.meshes.retain(|k, m| {
                let keep = keys.contains(k);
                if !keep {
                    gl.delete_vertex_array(m.vao);
                    gl.delete_buffer(m.vbo);
                }
                keep
            });
            for it in items {
                let need = self.meshes.get(&it.key).map_or(true, |m| m.version != it.version);
                if !need {
                    continue;
                }
                let m = match self.meshes.remove(&it.key) {
                    Some(m) => m,
                    None => {
                        let vao = gl.create_vertex_array().unwrap();
                        let vbo = gl.create_buffer().unwrap();
                        gl.bind_vertex_array(Some(vao));
                        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
                        let stride = 10 * 4;
                        gl.enable_vertex_attrib_array(0);
                        gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
                        gl.enable_vertex_attrib_array(1);
                        gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, stride, 12);
                        gl.enable_vertex_attrib_array(2);
                        gl.vertex_attrib_pointer_f32(2, 4, glow::FLOAT, false, stride, 24);
                        GpuMesh { vao, vbo, count: 0, version: u64::MAX }
                    }
                };
                gl.bind_vertex_array(Some(m.vao));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(m.vbo));
                let bytes: &[u8] = std::slice::from_raw_parts(it.data.as_ptr() as *const u8, it.data.len() * 4);
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::DYNAMIC_DRAW);
                self.meshes.insert(
                    it.key,
                    GpuMesh { count: (it.data.len() / 10) as i32, version: it.version, ..m },
                );
            }
            gl.bind_vertex_array(None);
        }
    }

    pub fn paint(&mut self, gl: &glow::Context, vp: Mat4, eye: Vec3, items: &[DrawItem]) {
        self.sync(gl, items);
        unsafe {
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(true);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.disable(glow::CULL_FACE);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.use_program(Some(self.program));
            gl.uniform_matrix_4_f32_slice(self.u_vp.as_ref(), false, &vp.to_cols_array());
            gl.uniform_3_f32(self.u_eye.as_ref(), eye.x, eye.y, eye.z);
            for pass_transparent in [false, true] {
                gl.depth_mask(!pass_transparent);
                for it in items.iter().filter(|i| i.transparent == pass_transparent) {
                    let Some(m) = self.meshes.get(&it.key) else { continue };
                    if m.count == 0 {
                        continue;
                    }
                    gl.uniform_1_f32(self.u_unlit.as_ref(), if it.unlit { 1.0 } else { 0.0 });
                    gl.bind_vertex_array(Some(m.vao));
                    gl.draw_arrays(if it.lines { glow::LINES } else { glow::TRIANGLES }, 0, m.count);
                }
            }
            gl.bind_vertex_array(None);
            gl.use_program(None);
            gl.depth_mask(true);
            gl.disable(glow::DEPTH_TEST);
        }
    }
}
