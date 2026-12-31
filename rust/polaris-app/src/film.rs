//! A video behind the window, painted by the graphics card (`film.wgsl`). `polaris_core::film`
//! reads its pictures. Without a card there is only the first one, which lies under this.

use crate::app::Msg;
use crate::later::Later;
use crate::view::El;
use iced::wgpu;
use iced::widget::shader::{self, Pipeline, Primitive, Viewport};
use iced::{Event, Length, Rectangle, Size, mouse, window};
use polaris_core::film::{Film, RATE, planes};
use std::sync::Arc;
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

const GAP: Duration = Duration::from_nanos(1_000_000_000 / RATE as u64);

/// The picture that shows.
#[derive(Debug, Default)]
pub struct Reel {
    picture: Option<Arc<Vec<u8>>>,
    /// Which one it is, of all that were shown.
    n: u64,
    /// When the next one is due.
    next: Option<Instant>,
}

impl Reel {
    /// Takes the next picture when it is due, and says when to look again.
    fn step(&mut self, now: Instant, take: impl FnOnce() -> Result<Vec<u8>, TryRecvError>) -> Option<Instant> {
        if let Some(due) = self.next.filter(|due| now < *due) {
            return Some(due);
        }
        self.next = match take() {
            Ok(picture) => {
                (self.picture, self.n) = (Some(Arc::new(picture)), self.n + 1);
                // One that is late does not make the next ones hurry.
                Some(self.next.map_or(now, |due| due + GAP).max(now + GAP / 2))
            }
            Err(TryRecvError::Empty) => Some(now + GAP / 4),
            Err(TryRecvError::Disconnected) => None,
        };
        self.next
    }
}

struct Screen {
    film: Arc<Film>,
    plays: bool,
    radius: f32,
}

impl shader::Program<Msg> for Screen {
    type State = Reel;
    type Primitive = Prim;

    fn update(&self, reel: &mut Reel, event: &Event, _: Rectangle, _: mouse::Cursor) -> Option<shader::Action<Msg>> {
        match event {
            Event::Window(window::Event::RedrawRequested(now)) if self.plays => reel.step(*now, || self.film.next()).map(shader::Action::request_redraw_at),
            _ => None,
        }
    }

    fn draw(&self, reel: &Reel, _: mouse::Cursor, _: Rectangle) -> Prim {
        Prim { film: self.film.clone(), picture: reel.picture.clone(), n: reel.n, radius: self.radius }
    }
}

#[derive(Debug)]
pub struct Prim {
    film: Arc<Film>,
    picture: Option<Arc<Vec<u8>>>,
    n: u64,
    radius: f32,
}

struct Made {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

/// What the graphics card holds of the picture.
struct Held {
    size: (u32, u32),
    /// The film's address, and the picture's number.
    shows: Option<(usize, u64)>,
    parts: [wgpu::Texture; 3],
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
}

pub struct Pipe {
    format: wgpu::TextureFormat,
    /// Made with the first video.
    made: Option<Later<Made>>,
    held: Option<Held>,
}

impl Pipeline for Pipe {
    fn new(_: &wgpu::Device, _: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        Pipe { format, made: None, held: None }
    }
}

impl Made {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let name = Some("film");
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: name, source: wgpu::ShaderSource::Wgsl(include_str!("film.wgsl").into()) });
        let entry = |binding: u32, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let part = wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: name,
            entries: &[
                entry(0, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }),
                entry(1, part),
                entry(2, part),
                entry(3, part),
                entry(4, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: name, bind_group_layouts: &[&layout], push_constant_ranges: &[] });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: name,
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { label: name, mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        Made { pipeline, layout, sampler }
    }
}

impl Held {
    fn new(made: &Made, device: &wgpu::Device, size: (u32, u32)) -> Self {
        let parts = planes(size.0, size.1).map(|(_, width, height)| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("film"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("film"), size: UNIFORM as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let views = parts.each_ref().map(|part| part.create_view(&wgpu::TextureViewDescriptor::default()));
        let entry = |binding: u32, resource| wgpu::BindGroupEntry { binding, resource };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film"),
            layout: &made.layout,
            entries: &[
                entry(0, uniform.as_entire_binding()),
                entry(1, wgpu::BindingResource::TextureView(&views[0])),
                entry(2, wgpu::BindingResource::TextureView(&views[1])),
                entry(3, wgpu::BindingResource::TextureView(&views[2])),
                entry(4, wgpu::BindingResource::Sampler(&made.sampler)),
            ],
        });
        Held { size, shows: None, parts, uniform, group }
    }
}

/// Bytes of the `Screen` in `film.wgsl`.
const UNIFORM: usize = 32;

fn uniform(window: Size, radius: f32, linear: bool, size: (u32, u32)) -> Vec<u8> {
    [window.width, window.height, radius, f32::from(linear), size.0 as f32, size.1 as f32, 0.0, 0.0].into_iter().flat_map(f32::to_ne_bytes).collect()
}

impl Primitive for Prim {
    type Pipeline = Pipe;

    fn prepare(&self, pipe: &mut Pipe, device: &wgpu::Device, queue: &wgpu::Queue, bounds: &Rectangle, _: &Viewport) {
        let format = pipe.format;
        let made = pipe.made.get_or_insert_with(|| {
            let device = device.clone();
            Later::new(move || Made::new(&device, format))
        });
        let Some((made, _)) = made.get() else { return };
        let size = (self.film.width, self.film.height);
        let held = match &mut pipe.held {
            Some(held) if held.size == size => held,
            held => held.insert(Held::new(made, device, size)),
        };
        let shows = (Arc::as_ptr(&self.film) as usize, self.n);
        if held.shows != Some(shows) {
            let picture = self.picture.as_deref().unwrap_or(&self.film.first);
            for (part, (from, width, height)) in held.parts.iter().zip(planes(size.0, size.1)) {
                queue.write_texture(
                    part.as_image_copy(),
                    &picture[from..],
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width), rows_per_image: Some(height) },
                    wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                );
            }
            held.shows = Some(shows);
        }
        queue.write_buffer(&held.uniform, 0, &uniform(bounds.size(), self.radius, format.is_srgb(), size));
    }

    fn draw(&self, pipe: &Pipe, pass: &mut wgpu::RenderPass<'_>) -> bool {
        if let (Some((made, _)), Some(held)) = (pipe.made.as_ref().and_then(Later::get), &pipe.held) {
            pass.set_pipeline(&made.pipeline);
            pass.set_bind_group(0, &held.group, &[]);
            pass.draw(0..3, 0..1);
        }
        true
    }
}

/// The video over all of its place. It goes on while it `plays`, and takes no clicks.
pub fn screen<'a>(film: Arc<Film>, plays: bool, radius: f32) -> El<'a> {
    iced::widget::shader(Screen { film, plays, radius }).width(Length::Fill).height(Length::Fill).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shader_is_sound() {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(include_str!("film.wgsl")).expect("film.wgsl parses");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).expect("film.wgsl is valid");
        let screen = module.types.iter().find(|(_, t)| t.name.as_deref() == Some("Screen")).unwrap().1;
        let naga::TypeInner::Struct { span, .. } = screen.inner else { panic!("{screen:?}") };
        assert_eq!((span as usize, uniform(Size::new(1366.0, 768.0), 10.0, true, (1280, 720)).len()), (UNIFORM, UNIFORM));
    }

    #[test]
    fn its_pictures_come_at_their_pace() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut reel = Reel::default();
        let mut taken = 0u8;
        let mut take = |reel: &mut Reel, ms: u64| {
            let next = reel.step(at(ms), || {
                taken += 1;
                Ok(vec![taken])
            });
            (reel.picture.as_ref().unwrap()[0], next.unwrap() - at(ms))
        };
        // The window is drawn sixty times a second for something else: a second has 24 of them.
        for frame in 0..60 {
            take(&mut reel, frame * 1000 / 60);
        }
        assert_eq!(take(&mut reel, 1000).0, 25);
        // Away for a minute, it goes on with the next one, not with all it missed.
        let (picture, wait) = take(&mut reel, 61_000);
        assert!(picture == 26 && wait >= GAP / 2 && wait <= GAP, "{picture} {wait:?}");

        // None is ready yet: it looks again soon. None will ever come: it does not.
        let mut reel = Reel::default();
        assert_eq!(reel.step(at(0), || Err(TryRecvError::Empty)), Some(at(0) + GAP / 4));
        assert_eq!(reel.step(at(100), || Err(TryRecvError::Disconnected)), None);
        assert!(reel.picture.is_none(), "the first picture stays");
    }
}
