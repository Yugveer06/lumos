//! Elements that blur what was drawn before them.

use i_slint_core::lengths::LogicalRect;
use skia_safe::{
    BlendMode, Canvas, Contains, FilterMode, IRect, Image, Paint, RRect, Rect, TileMode,
};

const PIXEL: usize = 4;
/// A blur this wide looks the same at half the size, for a quarter of the work.
const SHRINKS_BY: i32 = 2;
/// Skia rounds differently at the edges of what it is told to draw, which is no
/// change to blur everything again for.
const ROUNDING: u8 = 4;

/// What is below an element. Kept so that it is only blurred again once it changes,
/// and to know the parts of it that are not drawn again now. In the window, the
/// element itself covers those.
struct Backdrop {
    /// What the element blurs, with all that shines into it.
    area: LogicalRect,
    place: IRect,
    sigma: f32,
    pixels: Vec<u8>,
    blurred: Image,
}

#[derive(Default)]
pub struct Backdrops {
    /// From the frames before.
    known: Vec<Backdrop>,
    drawn: Vec<Backdrop>,
    /// The parts of the window that are drawn again now.
    fresh: Vec<IRect>,
    outdated: Vec<LogicalRect>,
}

pub struct Blur {
    pub shape: RRect,
    pub sigma: f32,
    pub strength: f32,
    /// The shape in the window.
    pub inside: LogicalRect,
    /// The same with all that shines into it.
    pub area: LogicalRect,
    pub place: IRect,
}

impl Backdrops {
    pub fn begin_frame(&mut self, fresh: Vec<IRect>) {
        self.fresh = fresh;
    }

    /// Forgets elements that are gone: they would have been drawn. Returns where
    /// something has changed outside of what was drawn, which is up to the next frame.
    pub fn end_frame(&mut self, was_drawn: impl Fn(&LogicalRect) -> bool) -> Vec<LogicalRect> {
        self.known.retain(|backdrop| !was_drawn(&backdrop.area));
        self.known.append(&mut self.drawn);
        std::mem::take(&mut self.outdated)
    }

    /// Replaces what was drawn inside of a shape by the same, blurred.
    pub fn draw(&mut self, canvas: &Canvas, blur: &Blur) {
        let window = IRect::from_size(canvas.base_layer_size());
        let Some(place) = IRect::intersect(&blur.place, &window) else {
            return;
        };
        let is_same = |known: &Backdrop| known.place == place && known.sigma == blur.sigma;
        let known = self.known.iter().position(is_same);
        let known = known.map(|position| self.known.remove(position));
        let is_all_fresh = self.fresh.iter().any(|fresh| fresh.contains(place));
        let is_new = known.is_none();
        let (mut pixels, blurred) = match known {
            Some(known) => (known.pixels, Some(known.blurred)),
            None => (vec![0; bytes(place)], None),
        };
        let mut has_changed = false;
        if is_new {
            has_changed |= update(canvas, &mut pixels, place, place);
        } else {
            for fresh in &self.fresh {
                if let Some(part) = IRect::intersect(fresh, &place) {
                    has_changed |= update(canvas, &mut pixels, place, part);
                }
            }
        }
        let blurred = match blurred.filter(|_| !has_changed) {
            Some(blurred) => blurred,
            None => match blurred_copy(canvas, &pixels, place, blur.sigma) {
                Some(blurred) => blurred,
                None => return,
            },
        };
        paint(canvas, blur, place, &blurred);
        if has_changed && !is_all_fresh {
            self.outdated.push(if is_new { blur.area } else { blur.inside });
        }
        // Without all of it, there are pixels of the element itself among them.
        if !is_new || is_all_fresh {
            self.drawn.push(Backdrop {
                area: blur.area,
                place,
                sigma: blur.sigma,
                pixels,
                blurred,
            });
        }
    }
}

fn bytes(place: IRect) -> usize {
    place.width() as usize * place.height() as usize * PIXEL
}

fn info(canvas: &Canvas, size: skia_safe::ISize) -> skia_safe::ImageInfo {
    let color_type = canvas.image_info().color_type();
    let color_type =
        if color_type.bytes_per_pixel() == PIXEL { color_type } else { skia_safe::ColorType::N32 };
    skia_safe::ImageInfo::new(size, color_type, skia_safe::AlphaType::Premul, None)
}

/// Takes `part` of the window over into `pixels`, which are those of `place`.
/// Returns whether anything is different.
fn update(canvas: &Canvas, pixels: &mut [u8], place: IRect, part: IRect) -> bool {
    let width = part.width() as usize * PIXEL;
    let mut now = vec![0; bytes(part)];
    if !canvas.read_pixels(&info(canvas, part.size()), &mut now, width, (part.left, part.top)) {
        return false;
    }
    let row_width = place.width() as usize * PIXEL;
    let left = (part.left - place.left) as usize * PIXEL;
    let top = (part.top - place.top) as usize;
    let rows = pixels.chunks_exact_mut(row_width).skip(top);
    let mut has_changed = false;
    for (row, now) in rows.zip(now.chunks_exact(width)) {
        let row = &mut row[left..left + width];
        if row != now && row.iter().zip(now).any(|(was, is)| was.abs_diff(*is) > ROUNDING) {
            row.copy_from_slice(now);
            has_changed = true;
        }
    }
    has_changed
}

fn blurred_copy(canvas: &Canvas, pixels: &[u8], place: IRect, sigma: f32) -> Option<Image> {
    let row_width = place.width() as usize * PIXEL;
    // SAFETY: The image is gone before `pixels` are; nothing else keeps it.
    let data = unsafe { skia_safe::Data::new_bytes(pixels) };
    let full = skia_safe::images::raster_from_data(&info(canvas, place.size()), data, row_width)?;
    let half = |length: i32| (length + SHRINKS_BY - 1) / SHRINKS_BY;
    let size = skia_safe::ISize::new(half(place.width()), half(place.height()));
    let all = Rect::from_isize(size);
    let mut small = skia_safe::surfaces::raster(&info(canvas, size), None, None)?;
    let mut copies = Paint::default();
    copies.set_blend_mode(BlendMode::Src);
    small.canvas().draw_image_rect_with_sampling_options(
        &full,
        None,
        all,
        FilterMode::Linear,
        &copies,
    );
    let small = small.image_snapshot();
    let sigma = sigma / SHRINKS_BY as f32;
    let blur = skia_safe::image_filters::blur((sigma, sigma), TileMode::Clamp, None, all)?;
    copies.set_image_filter(blur);
    let mut blurred = skia_safe::surfaces::raster(&info(canvas, size), None, None)?;
    blurred.canvas().draw_image(&small, (0, 0), Some(&copies));
    Some(blurred.image_snapshot())
}

fn paint(canvas: &Canvas, blur: &Blur, place: IRect, blurred: &Image) {
    // What is there may be see-through, and would show below the blurred copy.
    let mut replaces = Paint::default();
    if blur.strength < 1. {
        replaces.set_alpha_f(blur.strength);
    } else {
        replaces.set_blend_mode(BlendMode::Src);
    }
    canvas.save();
    canvas.clip_rrect(blur.shape, None, true);
    canvas.reset_matrix();
    canvas.draw_image_rect_with_sampling_options(
        blurred,
        None,
        Rect::from(place),
        FilterMode::Linear,
        &replaces,
    );
    canvas.restore();
}
