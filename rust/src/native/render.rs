use std::collections::HashMap;

use beatoraja::graphics::{Color, Rectangle, Shader, TextureRegion};
use beatoraja::skin::object::{Blend, Canvas, Paint, Rotation};
use sdl2::pixels::PixelFormatEnum;
use sdl2::rect::{FPoint, FRect, Rect};
use sdl2::render::{BlendMode, Canvas as SdlCanvas, ScaleMode, Texture, TextureCreator};
use sdl2::video::{Window, WindowContext};

struct Cached<'a> {
    texture: Texture<'a>,
    used: u64,
}

/// SDL's accelerated renderer owns the GPU textures. The library's immutable
/// image IDs let us upload just once and evict images no longer drawn.
pub struct Renderer<'a> {
    pub canvas: SdlCanvas<Window>,
    creator: &'a TextureCreator<WindowContext>,
    textures: HashMap<(u64, Shader), Cached<'a>>,
    frame: u64,
    clips: Vec<Rect>,
    pub size: (u32, u32),
    transform: (f32, f32, f32, f32),
}

impl<'a> Renderer<'a> {
    pub fn new(
        canvas: SdlCanvas<Window>,
        creator: &'a TextureCreator<WindowContext>,
        size: (u32, u32),
    ) -> Result<Self, String> {
        let mut renderer = Self {
            canvas,
            creator,
            textures: HashMap::new(),
            frame: 0,
            clips: Vec::new(),
            size,
            transform: (0.0, 0.0, 1.0, 1.0),
        };
        renderer.resize_logical(size)?;
        Ok(renderer)
    }

    pub fn resize_logical(&mut self, size: (u32, u32)) -> Result<(), String> {
        self.size = size;
        self.canvas
            .set_logical_size(size.0, size.1)
            .map_err(|error| error.to_string())
    }

    pub fn begin(&mut self, background: Color) {
        self.frame += 1;
        self.clips.clear();
        self.canvas.set_clip_rect(None);
        self.transform = (0.0, 0.0, 1.0, 1.0);
        self.canvas.set_draw_color(sdl_color(background));
        self.canvas.clear();
    }

    pub fn transform(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.transform = (x, y, w, h);
    }

    /// How many pixels of the screen one unit of the logical size takes
    pub fn density(&self) -> f32 {
        let (density, _) = self.canvas.scale();
        if density > 0.0 { density } else { 1.0 }
    }

    /// Lets `draw` use the pixels of the screen as its unit, with the origin at `(x, y)`.
    pub fn in_pixels(&mut self, (x, y): (f32, f32), draw: impl FnOnce(&mut Self)) {
        let density = self.density();
        let snap = |value: f32| (value * density).round() / density;
        let height = self.size.1 as f32;
        let origin = (snap(x), height - snap(height - y));
        let pixel = 1.0 / density;
        let outer = std::mem::replace(&mut self.transform, (origin.0, origin.1, pixel, pixel));
        draw(self);
        self.transform = outer;
    }

    pub fn present(&mut self) {
        self.canvas.present();
        // Video frames have a fresh texture ID for every decoded frame. Keep
        // only recent frames rather than accumulating hundreds of GPU images.
        let frame = self.frame;
        self.textures
            .retain(|(_, shader), value| *shader != Shader::Ffmpeg || frame - value.used <= 2);
        if self.frame % 120 == 0 {
            let frame = self.frame;
            self.textures
                .retain(|_, value| frame.saturating_sub(value.used) < 240);
        }
    }

    pub fn fill(&mut self, area: Rectangle, color: Color) {
        let area = self.target(area);
        if area.width() > 0.0 && area.height() > 0.0 {
            self.canvas.set_draw_color(sdl_color(color));
            self.canvas.set_blend_mode(BlendMode::Blend);
            let _ = self.canvas.fill_frect(area);
        }
    }

    pub fn logical_mouse(&self, x: i32, y: i32) -> (i32, i32) {
        // SDL applies the logical-size viewport to mouse events itself.
        let (dx, dy, sx, sy) = self.transform;
        (
            ((x as f32 - dx) / sx) as i32,
            ((self.size.1 as f32 - y as f32 - dy) / sy) as i32,
        )
    }

    /// The area in the units of the window.
    pub fn window_area(&self, area: Rectangle) -> Rect {
        let area = self.target(area);
        let to_window = |x: f32, y: f32| {
            let (mut window_x, mut window_y) = (0, 0);
            // SAFETY: the renderer is live, and SDL only writes to the two variables.
            unsafe {
                sdl2::sys::SDL_RenderLogicalToWindow(
                    self.canvas.raw(),
                    x,
                    y,
                    &mut window_x,
                    &mut window_y,
                );
            }
            (window_x, window_y)
        };
        let (left, top) = to_window(area.x(), area.y());
        let (right, bottom) = to_window(area.x() + area.width(), area.y() + area.height());
        let size = |from: i32, to: i32| (to - from).max(1) as u32;
        Rect::new(left, top, size(left, right), size(top, bottom))
    }

    fn target(&self, area: Rectangle) -> FRect {
        let (dx, dy, sx, sy) = self.transform;
        let (x, y) = (area.x * sx + dx, area.y * sy + dy);
        let (w, h) = (area.width * sx, area.height * sy);
        let left = x.min(x + w);
        let top = self.size.1 as f32 - y.max(y + h);
        FRect::new(left, top, w.abs(), h.abs())
    }

    fn texture(&mut self, image: &TextureRegion, shader: Shader) -> Option<&mut Texture<'a>> {
        // Sampling mode is set per draw; only pixel-transforming effects require
        // separate copies of the underlying image.
        let variant = match shader {
            Shader::Ffmpeg | Shader::Layer | Shader::DistanceField => shader,
            _ => Shader::Normal,
        };
        let key = (image.texture.id(), variant);
        let frame = self.frame;
        let cached = match self.textures.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let pixmap = image.texture.pixmap();
                if pixmap.width() == 0 || pixmap.height() == 0 {
                    return None;
                }
                let mut texture = self
                    .creator
                    .create_texture_static(PixelFormatEnum::RGBA32, pixmap.width(), pixmap.height())
                    .ok()?;
                let mut transformed = Vec::new();
                let pixels = if variant == Shader::Normal {
                    pixmap.pixels()
                } else {
                    transformed.extend_from_slice(pixmap.pixels());
                    for pixel in transformed.chunks_exact_mut(4) {
                        match variant {
                            Shader::Ffmpeg => pixel.swap(0, 2),
                            Shader::Layer if pixel[..3] == [0, 0, 0] => pixel[3] = 0,
                            Shader::DistanceField => {
                                // Bitmap distance fields use alpha to encode edge distance.
                                let alpha =
                                    ((pixel[3] as f32 - 112.0) * 8.0).clamp(0.0, 255.0) as u8;
                                pixel[..3].fill(255);
                                pixel[3] = alpha;
                            }
                            _ => {}
                        }
                    }
                    &transformed
                };
                texture
                    .update(None, pixels, pixmap.width() as usize * 4)
                    .ok()?;
                entry.insert(Cached {
                    texture,
                    used: frame,
                })
            }
        };
        cached.used = frame;
        Some(&mut cached.texture)
    }
}

fn sdl_color(color: Color) -> sdl2::pixels::Color {
    let [r, g, b, a] = color.clamped().to_rgba8();
    sdl2::pixels::Color::RGBA(r, g, b, a)
}

/// Source rectangles use the top-left origin, while skin destinations use the
/// bottom-left origin. Negative dimensions are flips rather than empty draws.
impl Canvas for Renderer<'_> {
    fn draw(
        &mut self,
        image: &TextureRegion,
        area: Rectangle,
        rotation: Option<Rotation>,
        paint: &Paint,
    ) {
        if area.width == 0.0
            || area.height == 0.0
            || image.width == 0
            || image.height == 0
            || paint.color.a <= 0.0
        {
            return;
        }
        let dest = self.target(area);
        let src = Rect::new(
            image.x.min(image.x.saturating_add(image.width)),
            image.y.min(image.y.saturating_add(image.height)),
            image.width.unsigned_abs(),
            image.height.unsigned_abs(),
        );
        let flip_x = (area.width < 0.0) != (image.width < 0);
        let flip_y = (area.height < 0.0) != (image.height < 0);
        let (angle, center) = rotation.map_or((0.0, None), |rotation| {
            (
                -f64::from(rotation.angle),
                Some(FPoint::new(
                    dest.width() * rotation.center.0,
                    dest.height() * (1.0 - rotation.center.1),
                )),
            )
        });
        let Some(texture) = self.texture(image, paint.shader) else {
            return;
        };
        let [r, g, b, a] = paint.color.clamped().to_rgba8();
        texture.set_color_mod(r, g, b);
        texture.set_alpha_mod(a);
        texture.set_scale_mode(if paint.shader == Shader::Normal {
            ScaleMode::Nearest
        } else {
            ScaleMode::Linear
        });
        texture.set_blend_mode(match paint.blend {
            Blend::Additive | Blend::Subtractive => BlendMode::Add,
            Blend::Multiply => BlendMode::Mul,
            _ => BlendMode::Blend,
        });
        if paint.blend == Blend::Invert {
            use sdl2::sys::{SDL_BlendFactor as Factor, SDL_BlendOperation as Operation};
            // The texture is live and belongs to this renderer. Backends that
            // cannot implement this custom blend retain normal alpha blending.
            unsafe {
                let mode = sdl2::sys::SDL_ComposeCustomBlendMode(
                    Factor::SDL_BLENDFACTOR_ONE_MINUS_DST_COLOR,
                    Factor::SDL_BLENDFACTOR_ZERO,
                    Operation::SDL_BLENDOPERATION_ADD,
                    Factor::SDL_BLENDFACTOR_ONE,
                    Factor::SDL_BLENDFACTOR_ZERO,
                    Operation::SDL_BLENDOPERATION_ADD,
                );
                let _ = sdl2::sys::SDL_SetTextureBlendMode(texture.raw(), mode);
            }
        }
        // The texture creator is independent of the canvas. The returned texture
        // lives in the cache, so split the borrow before issuing the draw call.
        let key = (
            image.texture.id(),
            match paint.shader {
                Shader::Ffmpeg | Shader::Layer | Shader::DistanceField => paint.shader,
                _ => Shader::Normal,
            },
        );
        let texture = &self.textures[&key].texture;
        let _ = self
            .canvas
            .copy_ex_f(texture, src, dest, angle, center, flip_x, flip_y);
    }

    fn push_clip(&mut self, area: Rectangle) -> bool {
        let rect = self.target(area);
        let rect = Rect::new(
            rect.x().floor() as i32,
            rect.y().floor() as i32,
            rect.width().ceil() as u32,
            rect.height().ceil() as u32,
        );
        let viewport = Rect::new(0, 0, self.size.0, self.size.1);
        let parent = self.clips.last().copied().unwrap_or(viewport);
        let Some(clip) = rect.intersection(parent) else {
            return false;
        };
        self.clips.push(clip);
        self.canvas.set_clip_rect(Some(clip));
        true
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
        self.canvas.set_clip_rect(self.clips.last().copied());
    }
}
