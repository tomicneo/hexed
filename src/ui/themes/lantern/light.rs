//! The light itself, put over each finished frame on the graphics card.
use super::{
    super::skin::Skin,
    room::{Colors, Reel, SCENE, WIDE, lantern},
};
use crate::ui::theme::{BG, RAISED};
use eframe::{
    egui::{self, Color32, Context, Id, ImageData, Mesh, Order, Painter, Rect, Shape, TextureId, Vec2, ViewportId, epaint::ClippedShape, pos2, vec2},
    egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor},
    wgpu,
};
use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

/// Menus and dialogs that throw a shadow of their own.
const BOXES: usize = 8;
/// Frames after which what belongs to a window or a card that is not drawn any more is dropped.
const KEPT: u32 = 120;

/// What everything stands in front of.
struct Wall {
    color: Color32,
    window: Rect,
    atlas: Vec2,
}

/// Letters and areas of one frame that stand off the wall, as triangles.
#[derive(Default, Clone)]
struct Raised {
    /// Position, place in the font's picture, and what: how high, how much it hides, whether it is read,
    /// how solid.
    vertices: Vec<[f32; 8]>,
    indices: Vec<u32>,
    /// Up to which index each clip rectangle goes.
    parts: Vec<(Rect, u32)>,
}

impl Raised {
    fn gather(shapes: &[ClippedShape], atlas: Vec2, window: Rect) -> Self {
        let wall = Wall { color: BG(), window, atlas };
        let mut out = Self::default();
        for s in shapes {
            let n = out.indices.len();
            let first = out.vertices.len();
            out.add(&s.shape, &wall);
            if out.indices.len() == n {
                continue;
            }
            let t = s.transform_after_tessellation;
            for v in &mut out.vertices[first..] {
                let p = t * pos2(v[0], v[1]);
                (v[0], v[1]) = (p.x, p.y);
            }
            match out.parts.last_mut() {
                Some(l) if l.0 == s.clip_rect => l.1 = out.indices.len() as u32,
                _ => out.parts.push((s.clip_rect, out.indices.len() as u32)),
            }
        }
        out
    }

    fn quad(&mut self, r: Rect, hides: f32, solid: f32) {
        let n = self.vertices.len() as u32;
        self.vertices.extend([r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()].map(|p| [p.x, p.y, -1.0, 0.0, 0.0, hides, 0.0, solid]));
        self.indices.extend([0, 1, 2, 2, 1, 3].map(|i| n + i));
    }

    /// A glow, which is a plate that ends softly.
    fn glow(&mut self, r: Rect, blur: f32, solid: f32) {
        const STEPS: i32 = 6;
        let each = 1.0 - (1.0 - solid.min(0.97)).powf(1.0 / STEPS as f32);
        for i in 0..STEPS {
            let r = r.expand(blur * (0.5 - i as f32 / STEPS as f32));
            if r.is_positive() {
                self.quad(r, PLATE, each);
            }
        }
    }

    /// Only the parts of a mesh that show letters.
    fn mesh(&mut self, m: &Mesh, by: Vec2, uv: Vec2, wall: Color32, ink: impl Fn(Color32) -> (Color32, f32)) {
        let n = self.vertices.len() as u32;
        self.vertices.extend(m.vertices.iter().map(|v| {
            let (c, solid) = ink(v.color);
            // What is almost like the wall is only there to throw a shadow.
            // A color already carries its own opacity, and what is dimmed is read as well.
            let clear = c.a() as f32 / 255.0;
            let off = (0..3).map(|i| (c[i] as f32 - wall[i] as f32 * clear).abs()).fold(0.0, f32::max);
            let read = off * solid / clear.max(0.01) > 40.0;
            [v.pos.x + by.x, v.pos.y + by.y, v.uv.x * uv.x, v.uv.y * uv.y, 1.0, 0.0, read as u8 as f32, solid]
        }));
        let letter = |t: &&[u32]| {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| m.vertices[i as usize].uv);
            a != b || b != c
        };
        self.indices.extend(m.indices.chunks_exact(3).filter(letter).flatten().map(|i| n + i));
    }

    /// The other parts, which are plates: brighter than the wall already, and what stands on them has
    /// to be read as well.
    fn plates(&mut self, m: &Mesh, wall: Color32) {
        for t in m.indices.chunks_exact(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| &m.vertices[i as usize]);
            if a.uv == b.uv && b.uv == c.uv && a.color != wall {
                let n = self.vertices.len() as u32;
                self.vertices.extend([a, b, c].map(|v| [v.pos.x, v.pos.y, -1.0, 0.0, 0.0, PLATE, 0.0, plate(v.color)]));
                self.indices.extend([n, n + 1, n + 2]);
            }
        }
    }

    fn add(&mut self, shape: &Shape, wall: &Wall) {
        match shape {
            Shape::Vec(v) => v.iter().for_each(|s| self.add(s, wall)),
            Shape::Text(t) => {
                for row in &t.galley.rows {
                    let by = t.pos.to_vec2() + row.pos.to_vec2();
                    let ink = |c: Color32| {
                        let c = t.override_text_color.unwrap_or(if c == Color32::PLACEHOLDER { t.fallback_color } else { c });
                        (c, c.a() as f32 / 255.0 * t.opacity_factor)
                    };
                    self.mesh(&row.visuals.mesh, by, Vec2::splat(1.0), wall.color, ink);
                }
            }
            Shape::Mesh(m) if m.texture_id == TextureId::default() => {
                self.plates(m, wall.color);
                self.mesh(m, Vec2::ZERO, wall.atlas, wall.color, |c| (c, c.a() as f32 / 255.0));
            }
            // What is painted over the wall is wall again, and what floats in front of it gets less light.
            Shape::Rect(r) if r.blur_width == 0.0 => match r.fill.a() {
                0 => {}
                255 if r.fill == wall.color => self.quad(r.rect, 0.0, 1.0),
                255 if r.fill == RAISED() => self.quad(r.rect, 0.35, 1.0),
                // What lies over the whole window behind a dialog.
                a if r.rect.contains_rect(wall.window) => self.quad(r.rect, 1.0, a as f32 / 255.0),
                _ => self.quad(r.rect, PLATE, plate(r.fill)),
            },
            // Not a shadow, which is dark.
            Shape::Rect(r) if r.fill.r().max(r.fill.g()).max(r.fill.b()) > 24 => self.glow(r.rect, r.blur_width, plate(r.fill)),
            _ => {}
        }
    }
}

/// New parts of the font's picture, until the graphics card has them.
type Letters = Vec<(Option<[usize; 2]>, Arc<egui::ColorImage>)>;

/// The font's picture on its way to the graphics card.
#[derive(Default)]
struct Post {
    letters: Mutex<Letters>,
    /// All of it is needed again, because the graphics card is another one.
    again: AtomicBool,
}

/// Everything the graphics card needs for one frame of one window.
struct Light {
    window: ViewportId,
    /// A whole window with everything written in it, or only a card.
    whole: bool,
    format: wgpu::TextureFormat,
    scene: Vec<[f32; 4]>,
    raised: Raised,
    reels: [Arc<Reel>; 2],
    post: Arc<Post>,
}

/// Puts the light over each finished frame.
struct Shade {
    format: wgpu::TextureFormat,
    post: Arc<Post>,
    begun: bool,
    ended: Option<Ended>,
}

/// A window whose frame has just been laid out.
struct Ended {
    window: ViewportId,
    area: Rect,
    /// What floats in it.
    boxes: Vec<Rect>,
    /// From its corner to that of the main window.
    to_root: Vec2,
}

/// The same light in a window pulled out of the main one, whose corner is `by` away from its own: it
/// comes from where the lantern really hangs on the desk. The lantern itself stays where it is.
fn seen_from(scene: &mut [[f32; 4]], size: Vec2, by: Vec2) {
    (scene[0][0], scene[0][1]) = (size.x, size.y);
    scene[1] = [size.x / 2.0, size.y / 2.0, size.y * 6.0, scene[1][3]];
    scene[2][0] += by.x;
    scene[3][..3].iter_mut().for_each(|y| *y += by.y);
    (scene[8][0], scene[8][1]) = (scene[8][0] + by.x, scene[8][1] + by.y);
    // The moth, the blade and the ring belong to places of the main window.
    (scene[9][3], scene[10][1], scene[11][3], scene[13][3]) = (0.0, 0.0, 0.0, 1.0);
}

/// Hangs it up. `format` is that of the window.
pub fn install(ctx: &Context, format: wgpu::TextureFormat) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("lantern-format"), format));
    ctx.add_plugin(Shade { format, post: Default::default(), begun: false, ended: None });
}

/// A small lantern in a card, which has turned for `tau` seconds.
pub fn card(p: &Painter, rect: Rect, skin: &Skin, id: Id, tau: f32) {
    static TITLE: LazyLock<Arc<Reel>> = LazyLock::new(|| Arc::new(Reel::title()));
    let Some(format) = p.ctx().data(|d| d.get_temp::<wgpu::TextureFormat>(Id::unique("lantern-format"))) else { return };
    let (w, h, r) = (rect.width(), rect.height(), rect.height() * 0.17);
    let colors = Colors::now(skin.strength);
    let corner = rect.min * p.pixels_per_point();
    let scene = vec![
        [w, h, p.pixels_per_point(), tau],
        [w * 0.5, h * 0.5, h * 4.0, 0.0],
        [w - r * 1.45, r * 1.75, r, (2.0 + 0.4 * tau) % 32.0],
        [h * 0.10, h * 0.90, h * 0.5, 1.0],
        [colors.flame[0], colors.flame[1], colors.flame[2], 1.0],
        [TITLE.rows as f32, TITLE.rows as f32, 1.0, 0.0],
        [0.0, 0.0, 1.0, w * 0.5],
        [0.05, 0.0155, 0.0, 1.0],
        [0.0; 4],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0; 4],
        [0.0; 4],
        [0.0; 4],
        [0.0, 0.006, 0.0, 0.0],
        [corner.x, corner.y, p.opacity(), format.is_srgb() as u8 as f32],
        [0.0; 4],
        colors.ground,
        colors.ends[0],
        colors.ends[1],
    ];
    let light = Light { window: ViewportId(id), whole: false, format, scene, raised: Raised::default(), reels: [TITLE.clone(), TITLE.clone()], post: Default::default() };
    p.add(egui_wgpu::Callback::new_paint_callback(rect, light));
}

impl egui::Plugin for Shade {
    fn debug_name(&self) -> &'static str {
        "lantern"
    }

    /// The output of a window pulled out comes when egui is back at the one it belongs to, so what is
    /// to be known about it is noted here.
    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let (ctx, window) = (ui.ctx(), ui.ctx().viewport_id());
        let area = ctx.content_rect();
        let boxes = ctx.memory(|m| {
            let layers = m.areas().visible_layer_ids();
            let floating = layers.into_iter().filter(|l| matches!(l.order, Order::Middle | Order::Foreground | Order::Tooltip));
            floating.filter_map(|l| m.area_rect(l.id)).filter(|r| r.is_positive() && r.area() < area.area() * 0.8).take(BOXES).collect()
        });
        let corner = |id| ctx.input(|i| i.raw.viewports.get(&id).and_then(|v| v.inner_rect)).map(|r: Rect| r.min);
        let to_root = corner(ViewportId::ROOT).zip(corner(window)).map_or(vec2(area.width() + 60.0, 0.0), |(root, here)| root - here);
        self.ended = Some(Ended { window, area, boxes, to_root });
    }

    fn output_hook(&mut self, ctx: &Context, output: &mut egui::FullOutput) {
        let Some(Ended { window, area, boxes, to_root }) = self.ended.take() else { return };
        let shared = lantern(ctx);
        let mut l = shared.lock().unwrap();
        if window == ViewportId::ROOT && !std::mem::take(&mut l.told) {
            l.lit = false;
        }
        if !l.lit {
            // Nobody would fetch the letters, so they start anew when the lantern is lit again.
            self.begun = false;
            self.post.letters.lock().unwrap().clear();
            return;
        }
        self.begun &= !self.post.again.swap(false, Ordering::Relaxed);
        let (whole, size) = ctx.fonts(|f| ((!self.begun).then(|| f.image()), f.font_image_resolution()));
        let mut letters = self.post.letters.lock().unwrap();
        if let Some(image) = whole {
            letters.clear();
            letters.push((None, Arc::new(image)));
            self.begun = true;
        } else {
            for d in output.textures_delta.set.get(&TextureId::default()).into_iter().flatten() {
                let ImageData::Color(image) = &d.image;
                if d.pos.is_none() {
                    letters.clear();
                }
                letters.push((d.pos, image.clone()));
            }
        }
        drop(letters);

        if area.area() <= 0.0 {
            return;
        }
        let mut scene = l.scene.to_vec();
        (scene[0][2], scene[15][3]) = (output.pixels_per_point, self.format.is_srgb() as u8 as f32);
        scene[13][1] = boxes.len() as f32;
        if window != ViewportId::ROOT {
            seen_from(&mut scene, area.size(), to_root);
        }
        scene.extend((0..BOXES).map(|i| boxes.get(i).map_or([0.0; 4], |r| [r.left(), r.top(), r.right(), r.bottom()])));
        let light = Light {
            window,
            whole: true,
            format: self.format,
            scene,
            raised: Raised::gather(&output.shapes, vec2(size[0] as f32, size[1] as f32), area),
            reels: [l.old.clone(), l.new.clone()],
            post: self.post.clone(),
        };
        output.shapes.push(ClippedShape::new(area, Shape::Callback(egui_wgpu::Callback::new_paint_callback(area, light))));
    }
}

// ------------------------------------------------- The graphics card

struct Window {
    /// Frames since it was last drawn.
    idle: u32,
    size: [u32; 2],
    /// What stands off the wall, and the same ever coarser.
    levels: Vec<wgpu::TextureView>,
    halves: Vec<wgpu::BindGroup>,
    scene: wgpu::Buffer,
    vertices: Option<wgpu::Buffer>,
    indices: Option<wgpu::Buffer>,
    relief: wgpu::TextureView,
    raise: wgpu::BindGroup,
    /// Both reels, and the light worked out from them.
    reels: [Arc<Reel>; 2],
    draw: wgpu::BindGroup,
}

struct Gpu {
    layouts: [wgpu::BindGroupLayout; 3],
    light: wgpu::RenderPipeline,
    raise: wgpu::RenderPipeline,
    halve: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    letters: Option<(wgpu::Texture, wgpu::BindGroup)>,
    windows: HashMap<ViewportId, Window>,
}

// In the coarse views a letter is a few thousandths, and the light goes out within one step of 256.
const RELIEF: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const LEVELS: u32 = 7;
/// How much of the light a plate behind text keeps away.
const PLATE: f32 = 0.93;

/// How much of a plate `c` makes. A thin one takes as much from the text on it as a solid one.
fn plate(c: Color32) -> f32 {
    (c.a() as f32 / 255.0 * 8.0).min(1.0)
}

impl Gpu {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("lantern"), source: wgpu::ShaderSource::Wgsl(include_str!("light.wgsl").into()) });
        let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let uniform = wgpu::BindGroupLayoutEntry { binding: 0, visibility: both, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None };
        let texture = |binding, filterable| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let sampler = wgpu::BindGroupLayoutEntry { binding: 4, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None };
        let layout = |entries: &[_]| device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("lantern"), entries });
        let layouts = [layout(&[uniform, texture(1, false), texture(2, false), texture(3, true), sampler]), layout(&[uniform, sampler, texture(5, true)]), layout(&[texture(0, true)])];
        let pipeline = |vertex: &str, fragment: &str, groups: &[Option<&wgpu::BindGroupLayout>], buffers: &[Option<wgpu::VertexBufferLayout>], format, blend| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("lantern"), bind_group_layouts: groups, immediate_size: 0 });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("lantern"),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &module, entry_point: Some(vertex), compilation_options: Default::default(), buffers },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(fragment), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })] }),
                multiview_mask: None,
                cache: None,
            })
        };
        let vertex = wgpu::VertexBufferLayout { array_stride: 32, step_mode: wgpu::VertexStepMode::Vertex, attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4] };
        Self {
            light: pipeline("whole", "light", &[Some(&layouts[0])], &[], format, Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)),
            raise: pipeline("raise", "raised", &[Some(&layouts[1]), Some(&layouts[2])], &[Some(vertex)], RELIEF, Some(wgpu::BlendState::ALPHA_BLENDING)),
            halve: pipeline("whole", "halve", &[Some(&layouts[1])], &[], RELIEF, None),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, mipmap_filter: wgpu::MipmapFilterMode::Linear, ..Default::default() }),
            layouts,
            letters: None,
            windows: HashMap::new(),
        }
    }

    fn learn_letters(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, new: Letters) {
        for (at, image) in new {
            let size = wgpu::Extent3d { width: image.width() as u32, height: image.height() as u32, depth_or_array_layers: 1 };
            if at.is_none() {
                let texture = texture(device, size, 1, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::COPY_DST);
                let group = group(device, &self.layouts[2], &[(0, wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())))]);
                self.letters = Some((texture, group));
            }
            let Some((texture, _)) = &self.letters else { continue };
            let [x, y] = at.unwrap_or_default().map(|v| v as u32);
            let pixels: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
            fill(queue, texture, wgpu::Origin3d { x, y, z: 0 }, &pixels, size);
        }
    }
}

fn texture(device: &wgpu::Device, size: wgpu::Extent3d, mip_level_count: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor { label: Some("lantern"), size, mip_level_count, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage: usage | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] })
}

fn fill(queue: &wgpu::Queue, texture: &wgpu::Texture, origin: wgpu::Origin3d, pixels: &[u8], size: wgpu::Extent3d) {
    let into = wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin, aspect: wgpu::TextureAspect::All };
    queue.write_texture(into, pixels, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size.width * 4), rows_per_image: None }, size);
}

fn group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, entries: &[(u32, wgpu::BindingResource)]) -> wgpu::BindGroup {
    let entries: Vec<_> = entries.iter().map(|(binding, r)| wgpu::BindGroupEntry { binding: *binding, resource: r.clone() }).collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("lantern"), layout, entries: &entries })
}

fn bytes<const N: usize>(v: &[[f32; N]]) -> Vec<u8> {
    v.iter().flatten().flat_map(|f| f.to_le_bytes()).collect()
}

/// Writes into a buffer that is made anew only when it has become too small.
fn put(device: &wgpu::Device, queue: &wgpu::Queue, buffer: &mut Option<wgpu::Buffer>, usage: wgpu::BufferUsages, data: &[u8]) {
    let need = data.len() as u64;
    if buffer.as_ref().is_none_or(|b| b.size() < need) {
        *buffer = Some(device.create_buffer(&wgpu::BufferDescriptor { label: Some("lantern"), size: need.next_power_of_two().max(1024), usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }));
    }
    if let Some(b) = buffer.as_ref().filter(|_| need > 0) {
        queue.write_buffer(b, 0, data);
    }
}

impl Window {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, gpu: &Gpu, size: [u32; 2], reels: &[Arc<Reel>; 2]) -> Self {
        let whole = wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 };
        let relief = texture(device, whole, LEVELS.min(size[0].max(size[1]).ilog2() + 1), RELIEF, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let levels: Vec<_> = (0..relief.mip_level_count()).map(|i| relief.create_view(&wgpu::TextureViewDescriptor { base_mip_level: i, mip_level_count: Some(1), ..Default::default() })).collect();
        let scene = device.create_buffer(&wgpu::BufferDescriptor { label: Some("lantern"), size: ((SCENE + BOXES) as u64) * 16, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let sampler = || wgpu::BindingResource::Sampler(&gpu.sampler);
        let half = |from: &wgpu::TextureView| group(device, &gpu.layouts[1], &[(0, scene.as_entire_binding()), (4, sampler()), (5, wgpu::BindingResource::TextureView(from))]);
        let halves: Vec<_> = levels.iter().map(half).collect();
        let nothing = texture(device, wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, 1, RELIEF, wgpu::TextureUsages::empty());
        let raise = half(&nothing.create_view(&Default::default()));
        let relief = relief.create_view(&Default::default());
        let draw = Self::punch(device, queue, gpu, &scene, &relief, reels);
        Self { idle: 0, size, levels, halves, scene, vertices: None, indices: None, relief, raise, reels: reels.clone(), draw }
    }

    fn punch(device: &wgpu::Device, queue: &wgpu::Queue, gpu: &Gpu, scene: &wgpu::Buffer, relief: &wgpu::TextureView, reels: &[Arc<Reel>; 2]) -> wgpu::BindGroup {
        let punched = reels.each_ref().map(|r| {
            let size = wgpu::Extent3d { width: WIDE as u32, height: r.rows as u32, depth_or_array_layers: 1 };
            let t = texture(device, size, 1, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::COPY_DST);
            fill(queue, &t, wgpu::Origin3d::ZERO, &r.pixels, size);
            t.create_view(&Default::default())
        });
        group(
            device,
            &gpu.layouts[0],
            &[
                (0, scene.as_entire_binding()),
                (1, wgpu::BindingResource::TextureView(&punched[0])),
                (2, wgpu::BindingResource::TextureView(&punched[1])),
                (3, wgpu::BindingResource::TextureView(relief)),
                (4, wgpu::BindingResource::Sampler(&gpu.sampler)),
            ],
        )
    }
}

fn pass<'a>(encoder: &'a mut wgpu::CommandEncoder, view: &wgpu::TextureView) -> wgpu::RenderPass<'a> {
    let color = wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } };
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor { label: Some("lantern"), color_attachments: &[Some(color)], ..Default::default() })
}

impl CallbackTrait for Light {
    fn prepare(&self, device: &wgpu::Device, queue: &wgpu::Queue, screen: &ScreenDescriptor, encoder: &mut wgpu::CommandEncoder, resources: &mut CallbackResources) -> Vec<wgpu::CommandBuffer> {
        // Where the graphics card has gone away nothing can be made any more. What is made is told to be bad when it is
        // written to. That costs the light, and no more.
        let errors = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let gpu = resources.entry::<Gpu>().or_insert_with(|| Gpu::new(device, self.format));
        if self.whole {
            gpu.learn_letters(device, queue, std::mem::take(&mut *self.post.letters.lock().unwrap()));
            if gpu.letters.is_none() {
                self.post.again.store(true, Ordering::Relaxed);
            }
        }
        let size = if self.whole { screen.size_in_pixels.map(|v| v.max(1)) } else { [1, 1] };
        let mut window = gpu.windows.remove(&self.window).filter(|w| w.size == size).unwrap_or_else(|| Window::new(device, queue, gpu, size, &self.reels));
        if !window.reels.iter().zip(&self.reels).all(|(a, b)| Arc::ptr_eq(a, b)) {
            window.draw = Window::punch(device, queue, gpu, &window.scene, &window.relief, &self.reels);
            window.reels = self.reels.clone();
        }
        queue.write_buffer(&window.scene, 0, &bytes(&self.scene));
        put(device, queue, &mut window.vertices, wgpu::BufferUsages::VERTEX, &bytes(&self.raised.vertices));
        put(device, queue, &mut window.indices, wgpu::BufferUsages::INDEX, &self.raised.indices.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<_>>());

        if crate::ui::stage::wrong(errors).is_some() {
            return vec![];
        }
        let mut p = pass(encoder, &window.levels[0]);
        if let (Some(v), Some(i), Some((_, letters))) = (&window.vertices, &window.indices, &gpu.letters)
            && !self.raised.indices.is_empty()
        {
            p.set_pipeline(&gpu.raise);
            p.set_bind_group(0, &window.raise, &[]);
            p.set_bind_group(1, letters, &[]);
            p.set_vertex_buffer(0, v.slice(..));
            p.set_index_buffer(i.slice(..), wgpu::IndexFormat::Uint32);
            let mut from = 0;
            for (clip, to) in &self.raised.parts {
                let edge = |v: f32, most: u32| (v * screen.pixels_per_point).round().clamp(0.0, most as f32) as u32;
                let [x0, x1] = [clip.min.x, clip.max.x].map(|v| edge(v, size[0]));
                let [y0, y1] = [clip.min.y, clip.max.y].map(|v| edge(v, size[1]));
                if x1 > x0 && y1 > y0 {
                    p.set_scissor_rect(x0, y0, x1 - x0, y1 - y0);
                    p.draw_indexed(from..*to, 0, 0..1);
                }
                from = *to;
            }
        }
        drop(p);
        for i in 1..window.levels.len() {
            let mut p = pass(encoder, &window.levels[i]);
            p.set_pipeline(&gpu.halve);
            p.set_bind_group(0, &window.halves[i - 1], &[]);
            p.draw(0..3, 0..1);
        }
        window.idle = 0;
        gpu.windows.insert(self.window, window);
        gpu.windows.retain(|_, w| {
            w.idle += 1;
            w.idle < KEPT
        });
        vec![]
    }

    fn paint(&self, _: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &CallbackResources) {
        let Some(gpu) = resources.get::<Gpu>() else { return };
        let Some(window) = gpu.windows.get(&self.window) else { return };
        pass.set_pipeline(&gpu.light);
        pass.set_bind_group(0, &window.draw, &[]);
        pass.draw(0..3, 0..1);
    }
}
