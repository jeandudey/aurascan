use std::cell::RefCell;

use glam::camera::rh::proj::opengl::perspective;
use glam::camera::rh::view::look_at_mat4;
use glam::{Mat4, Quat, Vec3};
use wgpu::util::DeviceExt;

mod head_mesh;

/// Samples per pixel, to smooth the edges.
const SAMPLE_COUNT: u32 = 4;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const CAMERA_POSITION: Vec3 = Vec3::new(0.0, 0.6, 5.5);
const CAMERA_TARGET: Vec3 = Vec3::new(0.0, -0.15, 0.0);

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    pos: [f32; 3],
    /// Zero for lines, which aren't lit.
    normal: [f32; 3],
    color: [f32; 3],
}

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    mvp: [[f32; 4]; 4],
    model: [[f32; 4]; 4],
}

impl Uniforms {
    fn new(model: Mat4, aspect: f32) -> Self {
        Self {
            mvp: (build_vp(aspect) * model).to_cols_array_2d(),
            model: model.to_cols_array_2d(),
        }
    }
}

/// Multisampled textures the scene is drawn into before being resolved into the caller's texture.
struct Targets {
    size: wgpu::Extent3d,
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
}

impl Targets {
    fn new(device: &wgpu::Device, size: wgpu::Extent3d, color_format: wgpu::TextureFormat) -> Self {
        let view = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size,
                    mip_level_count: 1,
                    sample_count: SAMPLE_COUNT,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };

        Self {
            size,
            color: view("msaa-color", color_format),
            depth: view("msaa-depth", DEPTH_FORMAT),
        }
    }
}

/// Owns only rendering resources. The caller supplies the device, queue, and
/// surface format, and drives resize/render with surface textures it owns.
pub struct Renderer {
    color_format: wgpu::TextureFormat,
    /// Created on the first frame and again when the size changes.
    targets: RefCell<Option<Targets>>,

    bust_pipeline: wgpu::RenderPipeline,
    bust_vertex_buf: wgpu::Buffer,
    bust_index_buf: wgpu::Buffer,
    bust_index_count: u32,
    bust_uniform_buf: wgpu::Buffer,
    bust_bind_group: wgpu::BindGroup,

    grid_pipeline: wgpu::RenderPipeline,
    grid_vertex_buf: wgpu::Buffer,
    grid_vertex_count: u32,
    grid_uniform_buf: wgpu::Buffer,
    grid_bind_group: wgpu::BindGroup,
}

impl Renderer {
    pub fn new(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(
                format!(
                    "const CAMERA_POSITION = vec3<f32>({:?}, {:?}, {:?});\n{SHADER}",
                    CAMERA_POSITION.x, CAMERA_POSITION.y, CAMERA_POSITION.z,
                )
                .into(),
            ),
        });

        let bust_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bust-uniform"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bust_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: bust_uniform_buf.as_entire_binding(),
            }],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let bust_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(color_format.into())],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: SAMPLE_COUNT,
                ..Default::default()
            },
            multiview_mask: None,
            cache: None,
        });

        let grid_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("grid-uniform"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let grid_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("grid-bind-group"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: grid_uniform_buf.as_entire_binding(),
            }],
        });

        let grid_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("grid"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main_grid"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: SAMPLE_COUNT,
                ..Default::default()
            },
            multiview_mask: None,
            cache: None,
        });

        let (bust_vertices, bust_indices) = head_mesh::head();

        let bust_vertex_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("bust-vtx"),
            contents: bytemuck::cast_slice(&bust_vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let bust_index_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("bust-idx"),
            contents: bytemuck::cast_slice(&bust_indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        // Below the neck.
        let grid_vertices = geometry::grid(12.0, 24, -2.1, [0.5, 0.5, 0.5], [0.3, 0.3, 0.3]);
        let grid_vertex_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("grid-vtx"),
            contents: bytemuck::cast_slice(&grid_vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });

        Self {
            color_format,
            targets: RefCell::new(None),

            bust_pipeline,
            bust_vertex_buf,
            bust_index_buf,
            bust_index_count: bust_indices.len() as u32,
            bust_uniform_buf,
            bust_bind_group,

            grid_pipeline,
            grid_vertex_buf,
            grid_vertex_count: grid_vertices.len() as u32,
            grid_uniform_buf,
            grid_bind_group,
        }
    }

    /// Renders into the given view. The caller owns the surface texture and is
    /// responsible for acquiring it and presenting afterwards.
    ///
    /// The angles are in degrees and `offset` moves the head from the center of the scene.
    pub fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        color_view: &wgpu::TextureView,
        yaw: f32,
        pitch: f32,
        roll: f32,
        offset: [f32; 3],
    ) {
        let size = color_view.texture().size();
        let aspect = size.width as f32 / size.height as f32;

        let mut targets = self.targets.borrow_mut();
        if targets.as_ref().is_none_or(|targets| targets.size != size) {
            *targets = Some(Targets::new(device, size, self.color_format));
        }
        let targets = targets.as_ref().unwrap();

        queue.write_buffer(
            &self.bust_uniform_buf,
            0,
            bytemuck::cast_slice(&[Uniforms::new(head_model(yaw, pitch, roll, offset), aspect)]),
        );
        queue.write_buffer(
            &self.grid_uniform_buf,
            0,
            bytemuck::cast_slice(&[Uniforms::new(Mat4::IDENTITY, aspect)]),
        );

        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.color,
                    resolve_target: Some(color_view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.1,
                            g: 0.1,
                            b: 0.12,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Discard,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth,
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
            rp.set_pipeline(&self.bust_pipeline);
            rp.set_bind_group(0, &self.bust_bind_group, &[]);
            rp.set_vertex_buffer(0, self.bust_vertex_buf.slice(..));
            rp.set_index_buffer(self.bust_index_buf.slice(..), wgpu::IndexFormat::Uint32);
            rp.draw_indexed(0..self.bust_index_count, 0, 0..1);

            rp.set_pipeline(&self.grid_pipeline);
            rp.set_bind_group(0, &self.grid_bind_group, &[]);
            rp.set_vertex_buffer(0, self.grid_vertex_buf.slice(..));
            rp.draw(0..self.grid_vertex_count, 0..1);
        }
        queue.submit(Some(encoder.finish()));
    }
}

fn build_vp(aspect: f32) -> Mat4 {
    let proj = perspective(45f32.to_radians(), aspect, 0.1, 100.0);
    let view = look_at_mat4(CAMERA_POSITION, CAMERA_TARGET, Vec3::Y);
    let flip_y = Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0)); // TODO: Feels wrong...
    flip_y * proj * view
}

fn head_model(yaw: f32, pitch: f32, roll: f32, offset: [f32; 3]) -> Mat4 {
    Mat4::from_translation(Vec3::from(offset)) * Mat4::from_quat(rotation(yaw, pitch, roll))
}

/// Rotation of the head, which faces +z, for angles in degrees as estimated from the camera image.
///
/// The view mirrors the user. In the camera image a positive yaw turns the face to the left, a
/// positive pitch turns it up and a positive roll tilts it clockwise. The angles apply in Z (roll),
/// Y (yaw), X (pitch) order.
fn rotation(yaw: f32, pitch: f32, roll: f32) -> Quat {
    Quat::from_euler(
        glam::EulerRot::ZYX,
        roll.to_radians(),
        yaw.to_radians(),
        -pitch.to_radians(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angles_turn_the_mirrored_head() {
        // Positive yaw and pitch turn the face to the right of the screen and up.
        assert!((rotation(30.0, 0.0, 0.0) * Vec3::Z).x > 0.4);
        assert!((rotation(0.0, 30.0, 0.0) * Vec3::Z).y > 0.4);
        // Positive roll tilts the top of the head to the left of the screen.
        assert!((rotation(0.0, 0.0, 30.0) * Vec3::Y).x < -0.4);
    }
}

const SHADER: &str = r#"
struct Uniforms { mvp: mat4x4<f32>, model: mat4x4<f32> };
@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) world: vec3<f32>,
};

@vertex
fn vs_main(
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
) -> VsOut {
    var out: VsOut;
    out.pos = u.mvp * vec4<f32>(pos, 1.0);
    out.color = color;
    // The model matrix only rotates and translates.
    out.normal = (u.model * vec4<f32>(normal, 0.0)).xyz;
    out.world = (u.model * vec4<f32>(pos, 1.0)).xyz;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let view = normalize(CAMERA_POSITION - in.world);
    let key = normalize(vec3<f32>(0.55, 0.65, 0.55));
    let fill = normalize(vec3<f32>(-0.8, 0.0, 0.5));

    // Wrapped around a bit so the shadows aren't harsh.
    let key_light = max((dot(n, key) + 0.25) / 1.25, 0.0);
    let fill_light = max(dot(n, fill), 0.0);
    let sky = 0.5 + 0.5 * n.y;
    let light = vec3<f32>(0.16, 0.17, 0.20)
        + vec3<f32>(0.10, 0.11, 0.13) * sky
        + vec3<f32>(0.78, 0.74, 0.70) * key_light
        + vec3<f32>(0.16, 0.20, 0.28) * fill_light;

    let highlight = pow(max(dot(n, normalize(key + view)), 0.0), 40.0) * 0.18;
    let rim = pow(1.0 - max(dot(n, view), 0.0), 3.0) * 0.35;

    let color = in.color * light + vec3<f32>(highlight) + vec3<f32>(0.25, 0.45, 0.70) * rim;
    return vec4<f32>(color, 1.0);
}

@fragment
fn fs_main_grid(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 0.55);
}
"#;

mod geometry {
    use super::*;

    pub fn grid(
        size: f32,
        divisions: u16,
        height: f32,
        color_mid: [f32; 3],
        color: [f32; 3],
    ) -> Vec<Vertex> {
        let half = size / 2.0;
        let step = size / divisions as f32;
        let center = divisions / 2;

        let mut vertices = Vec::with_capacity((divisions as usize + 1) * 4);
        for i in 0..=divisions {
            let p = -half + step * i as f32;
            let color = if i == center { color_mid } else { color };

            for pos in [
                [-half, height, p],
                [half, height, p],
                [p, height, -half],
                [p, height, half],
            ] {
                vertices.push(Vertex {
                    pos,
                    normal: [0.0; 3],
                    color,
                });
            }
        }
        vertices
    }
}
