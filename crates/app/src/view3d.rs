//! The 3D view: the layout model rendered with wgpu into an offscreen
//! texture (depth buffer, 4× anti-aliasing) that egui shows as an image.
//!
//! [`Renderer`] knows nothing of egui, so it can also render headless (see
//! the `render_preview` test). [`View3d`] is the egui side: camera input,
//! what to include, and keeping the GPU copy of the model up to date.

use eframe::egui::{self, Color32, Pos2, Rect, Sense, Vec2};
use eframe::egui_wgpu::{self, wgpu};
use railcraft_core::glam::{Mat4, Vec3, Vec4};
use railcraft_document::{Document, ModelGroup, Scene};
use wgpu::util::DeviceExt;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
const SHADER: &str = r#"
struct Uniforms {
    view_proj: mat4x4<f32>,
    light: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
};
struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec3<f32>,
};

@vertex
fn vs(v: VIn) -> VOut {
    var out: VOut;
    out.clip = u.view_proj * vec4<f32>(v.pos, 1.0);
    out.normal = v.normal;
    out.color = v.color;
    return out;
}

// The target is plain Rgba8Unorm, as egui wants: encode to sRGB here.
fn encode(c: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(pow(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2)), 1.0);
}

@fragment
fn fs(i: VOut) -> @location(0) vec4<f32> {
    let n = normalize(i.normal);
    let sun = max(dot(n, normalize(u.light.xyz)), 0.0);
    let sky = 0.5 + 0.5 * n.z;
    return encode(i.color * (0.18 + 0.22 * sky + 0.75 * sun));
}

@fragment
fn fs_line(i: VOut) -> @location(0) vec4<f32> {
    return encode(i.color);
}
"#;

/// An orbit camera around a target point; millimetres, Z up.
#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub target: Vec3,
    /// Around Z, radians.
    pub yaw: f32,
    /// Above the horizon, radians.
    pub pitch: f32,
    pub distance: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            target: Vec3::ZERO,
            yaw: -2.2,
            pitch: 0.6,
            distance: 3000.0,
        }
    }
}

impl Camera {
    pub fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + Vec3::new(cp * cy, cp * sy, sp) * self.distance
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let view = look_at(self.eye(), self.target, Vec3::Z);
        let proj = perspective(
            40f32.to_radians(),
            aspect.max(0.01),
            self.distance * 0.01,
            self.distance * 20.0,
        );
        proj * view
    }

    /// Look at the whole box from the current direction.
    pub fn fit(&mut self, lo: [f32; 3], hi: [f32; 3]) {
        let (lo, hi) = (Vec3::from(lo), Vec3::from(hi));
        // Aim at the upper part, where the track is, not at mid-leg.
        self.target = (lo + hi) / 2.0;
        self.target.z = lo.z + (hi.z - lo.z) * 0.8;
        self.distance = ((hi - lo).length() * 1.15).max(200.0);
    }

    pub fn orbit(&mut self, delta: Vec2) {
        self.yaw -= delta.x * 0.008;
        self.pitch = (self.pitch + delta.y * 0.008).clamp(-0.2, 1.55);
    }

    /// Move the target with the view, `delta` in pixels of a view `height` pixels high.
    pub fn pan(&mut self, delta: Vec2, height: f32) {
        let forward = (self.target - self.eye()).normalize();
        let right = forward.cross(Vec3::Z).normalize_or_zero();
        let up = right.cross(forward);
        let per_pixel = 2.0 * self.distance * (20f32.to_radians()).tan() / height.max(1.0);
        self.target += (-right * delta.x + up * delta.y) * per_pixel;
    }

    pub fn zoom(&mut self, scroll: f32) {
        self.distance = (self.distance * (-scroll * 0.002).exp()).clamp(50.0, 200_000.0);
    }
}

/// Right-handed view matrix.
fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Mat4 {
    let f = (target - eye).normalize();
    let s = f.cross(up).normalize();
    let u = s.cross(f);
    Mat4::from_cols(
        Vec4::new(s.x, u.x, -f.x, 0.0),
        Vec4::new(s.y, u.y, -f.y, 0.0),
        Vec4::new(s.z, u.z, -f.z, 0.0),
        Vec4::new(-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0),
    )
}

/// Right-handed perspective with depth 0..1, as wgpu wants.
fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let h = 1.0 / (fov_y / 2.0).tan();
    let r = far / (near - far);
    Mat4::from_cols(
        Vec4::new(h / aspect, 0.0, 0.0, 0.0),
        Vec4::new(0.0, h, 0.0, 0.0),
        Vec4::new(0.0, 0.0, r, -1.0),
        Vec4::new(0.0, 0.0, r * near, 0.0),
    )
}

fn linear(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn push_vertex(out: &mut Vec<u8>, pos: [f32; 3], normal: [f32; 3], color: [f32; 3]) {
    for v in pos.iter().chain(&normal).chain(&color) {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

struct Target {
    size: [u32; 2],
    msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
    /// Read back by the headless preview test.
    #[cfg_attr(not(test), allow(dead_code))]
    resolve: wgpu::Texture,
    resolve_view: wgpu::TextureView,
}

/// Draws a [`Scene`] into a texture.
pub struct Renderer {
    triangles: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    mesh: Option<(wgpu::Buffer, u32)>,
    grid: Option<(wgpu::Buffer, u32)>,
    target: Option<Target>,
}

impl Renderer {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("railcraft 3d"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("railcraft 3d uniforms"),
            size: 80,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3];
        let pipeline = |topology, fragment: &str, cull| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("railcraft 3d"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: 36,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attributes,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    cull_mode: cull,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: SAMPLES,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(FORMAT.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            triangles: pipeline(
                wgpu::PrimitiveTopology::TriangleList,
                "fs",
                Some(wgpu::Face::Back),
            ),
            lines: pipeline(wgpu::PrimitiveTopology::LineList, "fs_line", None),
            uniforms,
            bind_group,
            mesh: None,
            grid: None,
            target: None,
        }
    }

    /// Put the model on the GPU, with a floor grid under it.
    pub fn upload(&mut self, device: &wgpu::Device, scene: &Scene) {
        let mut data = Vec::new();
        let mut count = 0u32;
        for o in &scene.objects {
            let color = o.color.map(linear);
            for (p, n) in o.mesh.positions.iter().zip(&o.mesh.normals) {
                push_vertex(&mut data, *p, *n, color);
                count += 1;
            }
        }
        self.mesh = (count > 0).then(|| {
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("railcraft 3d mesh"),
                contents: &data,
                usage: wgpu::BufferUsages::VERTEX,
            });
            (buffer, count)
        });

        // Floor grid: 100 mm lines, every metre brighter.
        let (lo, hi) = scene.bounds().unwrap_or(([-1000.0; 3], [1000.0; 3]));
        let step = 100.0;
        let snap = |v: f32, up: bool| {
            let v = if up { v + 500.0 } else { v - 500.0 };
            (if up {
                (v / 1000.0).ceil()
            } else {
                (v / 1000.0).floor()
            }) * 1000.0
        };
        let (x0, x1, y0, y1) = (
            snap(lo[0], false),
            snap(hi[0], true),
            snap(lo[1], false),
            snap(hi[1], true),
        );
        let z = lo[2].min(0.0) - 0.5;
        let mut grid = Vec::new();
        let mut lines = 0u32;
        let (minor, major) = ([0.022f32; 3], [0.06f32; 3]);
        let mut x = x0;
        while x <= x1 + 0.1 {
            let c = if (x / 1000.0).fract().abs() < 1e-3 {
                major
            } else {
                minor
            };
            push_vertex(&mut grid, [x, y0, z], [0.0; 3], c);
            push_vertex(&mut grid, [x, y1, z], [0.0; 3], c);
            lines += 2;
            x += step;
        }
        let mut y = y0;
        while y <= y1 + 0.1 {
            let c = if (y / 1000.0).fract().abs() < 1e-3 {
                major
            } else {
                minor
            };
            push_vertex(&mut grid, [x0, y, z], [0.0; 3], c);
            push_vertex(&mut grid, [x1, y, z], [0.0; 3], c);
            lines += 2;
            y += step;
        }
        self.grid = Some((
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("railcraft 3d grid"),
                contents: &grid,
                usage: wgpu::BufferUsages::VERTEX,
            }),
            lines,
        ));
    }

    fn target(&mut self, device: &wgpu::Device, size: [u32; 2]) -> &Target {
        if self.target.as_ref().is_none_or(|t| t.size != size) {
            let texture = |label, format, samples, usage| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
            };
            let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
            let msaa = texture("railcraft 3d msaa", FORMAT, SAMPLES, attachment);
            let depth = texture("railcraft 3d depth", DEPTH, SAMPLES, attachment);
            let resolve = texture(
                "railcraft 3d image",
                FORMAT,
                1,
                attachment | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            );
            self.target = Some(Target {
                size,
                msaa: msaa.create_view(&Default::default()),
                depth: depth.create_view(&Default::default()),
                resolve_view: resolve.create_view(&Default::default()),
                resolve,
            });
        }
        self.target.as_ref().expect("just made")
    }

    /// Render a `size` pixel image of the model; returns the view to show.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
        camera: &Camera,
    ) -> &wgpu::TextureView {
        let size = [size[0].max(1), size[1].max(1)];
        let view_proj = camera.view_proj(size[0] as f32 / size[1] as f32);
        let light = Vec3::new(-0.45, -0.6, 0.85).normalize();
        let mut u = Vec::with_capacity(80);
        for v in view_proj
            .to_cols_array()
            .iter()
            .chain(&[light.x, light.y, light.z, 0.0])
        {
            u.extend_from_slice(&v.to_le_bytes());
        }
        queue.write_buffer(&self.uniforms, 0, &u);

        self.target(device, size);
        let target = self.target.as_ref().expect("made above");
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let [r, g, b] = crate::theme::palette().background_3d.map(|c| linear(c) as f64);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("railcraft 3d"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.msaa,
                    depth_slice: None,
                    resolve_target: Some(&target.resolve_view),
                    ops: wgpu::Operations {
                        // Stored as sRGB bytes; the shader encodes, so clear encoded too.
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: r.powf(1.0 / 2.2),
                            g: g.powf(1.0 / 2.2),
                            b: b.powf(1.0 / 2.2),
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.bind_group, &[]);
            if let Some((buffer, count)) = &self.grid {
                pass.set_pipeline(&self.lines);
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..*count, 0..1);
            }
            if let Some((buffer, count)) = &self.mesh {
                pass.set_pipeline(&self.triangles);
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..*count, 0..1);
            }
        }
        queue.submit([encoder.finish()]);
        &target.resolve_view
    }

    /// Read the last image back (for tests and previews): RGBA rows.
    #[cfg(test)]
    pub fn read_image(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> (u32, u32, Vec<u8>) {
        let t = self.target.as_ref().expect("rendered");
        let [w, h] = t.size;
        let row = (w * 4).div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &t.resolve,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).expect("gpu");
        let data = buffer.slice(..).get_mapped_range().expect("mapped");
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let start = (y * row) as usize;
            out.extend_from_slice(&data[start..start + (w * 4) as usize]);
        }
        (w, h, out)
    }
}

/// What the 3D view shows and how it is looked at.
pub struct View3d {
    pub camera: Camera,
    /// Groups shown (and exported).
    pub groups: Vec<ModelGroup>,
    /// Leave out what is on hidden layers.
    pub visible_only: bool,
    renderer: Option<Renderer>,
    texture: Option<egui::TextureId>,
    /// (document revision, groups, visible_only) the GPU copy was built from.
    built: Option<(u64, Vec<ModelGroup>, bool)>,
    bounds: Option<([f32; 3], [f32; 3])>,
    fitted: bool,
    pub triangles: usize,
}

impl Default for View3d {
    fn default() -> Self {
        Self {
            camera: Camera::default(),
            groups: ModelGroup::ALL.to_vec(),
            visible_only: true,
            renderer: None,
            texture: None,
            built: None,
            bounds: None,
            fitted: false,
            triangles: 0,
        }
    }
}

impl View3d {
    /// Look at the whole model again.
    pub fn fit(&mut self) {
        if let Some((lo, hi)) = self.bounds {
            self.camera.fit(lo, hi);
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, doc: &Document, rs: &egui_wgpu::RenderState) {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());

        // Input: drag to orbit, Shift- or right-drag to pan, scroll to zoom.
        let shift = ui.input(|i| i.modifiers.shift);
        let delta = response.drag_delta();
        if response.dragged_by(egui::PointerButton::Primary) && !shift {
            self.camera.orbit(delta);
        } else if response.dragged() {
            self.camera.pan(delta, rect.height());
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y + i.zoom_delta().ln() * 400.0);
            if scroll != 0.0 {
                self.camera.zoom(scroll);
            }
        }
        if response.double_clicked() {
            self.fit();
        }

        let mut renderer = self.renderer.take().unwrap_or_else(|| Renderer::new(&rs.device));
        let key = (doc.revision(), self.groups.clone(), self.visible_only);
        if self.built.as_ref() != Some(&key) {
            let scene = doc.model(&self.groups, self.visible_only);
            renderer.upload(&rs.device, &scene);
            self.triangles = scene.triangle_count();
            self.bounds = scene.bounds();
            self.built = Some(key);
            if !self.fitted && self.bounds.is_some() {
                self.fitted = true;
                self.fit();
            }
        }

        let ppp = ui.ctx().pixels_per_point();
        let size = [(rect.width() * ppp) as u32, (rect.height() * ppp) as u32];
        let view = renderer.render(&rs.device, &rs.queue, size, &self.camera).clone();
        let view = &view;
        let mut egui_renderer = rs.renderer.write();
        let id = match self.texture {
            Some(id) => {
                egui_renderer.update_egui_texture_from_wgpu_texture(
                    &rs.device,
                    view,
                    wgpu::FilterMode::Linear,
                    id,
                );
                id
            }
            None => {
                let id = egui_renderer.register_native_texture(&rs.device, view, wgpu::FilterMode::Linear);
                self.texture = Some(id);
                id
            }
        };
        drop(egui_renderer);
        self.renderer = Some(renderer);
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        ui.painter().image(id, rect, uv, Color32::WHITE);

        let hint = if self.triangles == 0 {
            "Nothing to show: add track, or switch benchwork on in the Benchwork panel".to_owned()
        } else {
            format!(
                "Drag to orbit · Shift- or right-drag to pan · scroll to zoom · double-click to fit · {} triangles",
                self.triangles
            )
        };
        ui.painter().text(
            rect.left_bottom() + Vec2::new(10.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            hint,
            egui::FontId::proportional(11.0),
            crate::theme::text_weak(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use railcraft_document::BenchworkChanges;

    /// Render the 3D view headless and check it shows something. With
    /// RAILCRAFT_PREVIEW=path set, the image is written there as a BMP.
    #[test]
    fn render_preview() {
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster_block(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        else {
            eprintln!("no GPU adapter here; skipping");
            return;
        };
        let (device, queue) =
            pollster_block(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("device");

        let mut doc = Document::new();
        // RAILCRAFT_PREVIEW_FILE=layout.railcraft renders that layout instead.
        if let Ok(file) = std::env::var("RAILCRAFT_PREVIEW_FILE") {
            doc.open(std::path::Path::new(&file)).unwrap();
            return render_doc(&device, &queue, &doc);
        }
        let mut last = doc
            .add_piece("marklin-k", "2200", None, None, None, None)
            .unwrap();
        for i in 0..20 {
            let article = if i % 10 < 4 { "2200" } else { "2221" };
            let at = railcraft_document::EndRef {
                piece: last.id,
                connector: 1,
            };
            last = doc
                .add_piece("marklin-k", article, Some(at), None, None, None)
                .unwrap();
        }
        doc.set_benchwork(BenchworkChanges {
            enabled: Some(true),
            style: Some(railcraft_core::BenchStyle::OpenGrid),
            ..Default::default()
        })
        .unwrap();
        // A straight on a bridge (no benchwork under it), narrower roadbed.
        let bridge = doc.layout().pieces[2].id.0;
        doc.set_track_support(&[bridge], railcraft_document::TrackSupport::None)
            .unwrap();
        doc.set_benchwork(BenchworkChanges {
            roadbed_width: Some(60.0),
            ..Default::default()
        })
        .unwrap();
        render_doc(&device, &queue, &doc);
    }

    fn render_doc(device: &wgpu::Device, queue: &wgpu::Queue, doc: &Document) {
        let scene = doc.model(&[], true);
        assert!(scene.triangle_count() > 1000);
        // RAILCRAFT_PREVIEW_GROUPS=roadbed,risers limits what is drawn.
        let scene = match std::env::var("RAILCRAFT_PREVIEW_GROUPS") {
            Ok(g) => {
                let groups: Vec<ModelGroup> = g
                    .split(',')
                    .filter_map(|g| serde_json::from_value(serde_json::json!(g)).ok())
                    .collect();
                doc.model(&groups, true)
            }
            Err(_) => scene,
        };

        let mut r = Renderer::new(device);
        r.upload(device, &scene);
        let mut camera = Camera::default();
        let (lo, hi) = scene.bounds().unwrap();
        camera.fit(lo, hi);
        // RAILCRAFT_PREVIEW_VIEW=yaw,pitch,zoom (degrees, degrees, factor).
        if let Ok(v) = std::env::var("RAILCRAFT_PREVIEW_VIEW") {
            let v: Vec<f32> = v.split(',').filter_map(|x| x.parse().ok()).collect();
            if let [yaw, pitch, zoom] = v[..] {
                camera.yaw = yaw.to_radians();
                camera.pitch = pitch.to_radians();
                camera.distance *= zoom;
            }
        }
        r.render(device, queue, [800, 500], &camera);
        let (w, h, pixels) = r.read_image(device, queue);
        let background = pixels
            .chunks(4)
            .filter(|p| p[..3] == crate::theme::palette().background_3d[..])
            .count();
        let total = (w * h) as usize;
        assert!(background < total * 9 / 10, "the model covers part of the image");

        if let Ok(path) = std::env::var("RAILCRAFT_PREVIEW") {
            std::fs::write(path, bmp(w, h, &pixels)).unwrap();
        }
    }

    fn pollster_block<F: std::future::Future>(f: F) -> F::Output {
        use std::task::{Context, Poll, Waker};
        let mut f = std::pin::pin!(f);
        let mut cx = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                return v;
            }
            std::thread::yield_now();
        }
    }

    fn bmp(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
        let row = (w * 3).div_ceil(4) * 4;
        let size = 54 + row * h;
        let mut out = Vec::with_capacity(size as usize);
        out.extend_from_slice(b"BM");
        for v in [size, 0, 54, 40] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&(w as i32).to_le_bytes());
        out.extend_from_slice(&(h as i32).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&24u16.to_le_bytes());
        for v in [0u32, row * h, 2835, 2835, 0, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for y in (0..h).rev() {
            let mut line = Vec::with_capacity(row as usize);
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                line.extend_from_slice(&[rgba[i + 2], rgba[i + 1], rgba[i]]);
            }
            line.resize(row as usize, 0);
            out.extend_from_slice(&line);
        }
        out
    }
}
