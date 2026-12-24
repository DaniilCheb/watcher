//! The tray icon. A port of `StatusPill.swift` squeezed into a square, because Linux and Windows
//! trays only show square icons: the pill's dark key with the most urgent group and its count.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use tiny_skia::*;

static MONO: &[u8] = include_bytes!("../fonts/SpaceMono-Regular.ttf");

#[derive(Clone, PartialEq, Default)]
pub struct Status {
    pub needs_you: usize,
    pub ready: usize,
    pub running: usize,
    pub warning: bool,
    /// "1 needs you, 3 ready for review". Used as the tooltip.
    pub summary: String,
}

fn hex(v: u32) -> Color {
    Color::from_rgba8((v >> 16) as u8, (v >> 8) as u8, v as u8, 255)
}

fn with_alpha(mut c: Color, a: f32) -> Color {
    c.set_alpha(a);
    c
}

fn paint(color: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color);
    p.anti_alias = true;
    p
}

fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish().unwrap()
}

fn stroke(width: f32) -> Stroke {
    Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() }
}

/// The check from `Theme.swift`, drawn in a `size` square at (x, y). `drawn` (0 to 1) is how
/// much of its stroke is there, from the short arm to the tip of the long one.
fn check(pixmap: &mut Pixmap, x: f32, y: f32, size: f32, color: Color, weight: f32, drawn: f32) {
    if drawn <= 0.0 {
        return;
    }
    let u = size / 24.0;
    let mut pb = PathBuilder::new();
    pb.move_to(x + 5.0 * u, y + 12.0 * u);
    pb.line_to(x + 9.0 * u, y + 16.0 * u);
    pb.line_to(x + 19.0 * u, y + 6.0 * u);
    let mut line = stroke(weight * u);
    if drawn < 1.0 {
        // The stroke's length is 4√2 + 10√2 units.
        let length = 14.0 * std::f32::consts::SQRT_2 * u;
        line.dash = StrokeDash::new(vec![length * drawn, length * 2.0], 0.0);
    }
    pixmap.stroke_path(&pb.finish().unwrap(), &paint(color), &line, Transform::identity(), None);
}

/// Draws text with its left edge at x and its baseline at y.
fn text(pixmap: &mut Pixmap, s: &str, x: f32, baseline: f32, px: f32, color: Color) -> f32 {
    let font = FontRef::try_from_slice(MONO).expect("bundled font");
    let scaled = font.as_scaled(PxScale::from(px));
    let mut pen = x;
    let (w, h) = (pixmap.width() as i32, pixmap.height() as i32);
    let rgba = color.to_color_u8();
    for ch in s.chars() {
        let id = scaled.glyph_id(ch);
        let glyph = id.with_scale_and_position(PxScale::from(px), ab_glyph::point(pen, baseline));
        if let Some(outline) = font.outline_glyph(glyph) {
            let bounds = outline.px_bounds();
            let data = pixmap.data_mut();
            outline.draw(|gx, gy, coverage| {
                let (px_, py_) = (bounds.min.x as i32 + gx as i32, bounds.min.y as i32 + gy as i32);
                if px_ < 0 || py_ < 0 || px_ >= w || py_ >= h {
                    return;
                }
                let i = ((py_ * w + px_) * 4) as usize;
                let a = coverage.clamp(0.0, 1.0) * rgba.alpha() as f32 / 255.0;
                // Source-over onto premultiplied pixels.
                for (c, v) in [rgba.red(), rgba.green(), rgba.blue()].into_iter().enumerate() {
                    data[i + c] = (v as f32 * a + data[i + c] as f32 * (1.0 - a)).round() as u8;
                }
                data[i + 3] = (255.0 * a + data[i + 3] as f32 * (1.0 - a)).round() as u8;
            });
        }
        pen += scaled.h_advance(id);
    }
    pen - x
}

fn width_of(s: &str, px: f32) -> f32 {
    let font = FontRef::try_from_slice(MONO).expect("bundled font");
    let scaled = font.as_scaled(PxScale::from(px));
    s.chars().map(|c| scaled.h_advance(scaled.glyph_id(c))).sum()
}

/// One moment of the icon's animation.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// The running arc's turn, 0 to 1.
    pub spin: f32,
    /// How bright the needs-you lamp's glow is, 0 to 1.
    pub glow: f32,
    /// How far a change from the previous status has got, 0 to 1. At 1 the previous status is gone.
    pub change: f32,
}

impl Frame {
    /// The resting picture: no motion.
    pub const STILL: Frame = Frame { spin: 0.0, glow: 0.5, change: 1.0 };
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Needs,
    Ready,
    Running,
    Idle,
}

fn kind(status: &Status) -> Kind {
    if status.needs_you > 0 {
        Kind::Needs
    } else if status.ready > 0 {
        Kind::Ready
    } else if status.running > 0 {
        Kind::Running
    } else {
        Kind::Idle
    }
}

fn shown_count(status: &Status) -> usize {
    match kind(status) {
        Kind::Needs => status.needs_you,
        Kind::Ready => status.ready,
        Kind::Running => status.running,
        Kind::Idle => 0,
    }
}

fn label_of(count: usize) -> String {
    if count > 99 { "99".to_string() } else { count.to_string() }
}

/// Where the glyph and the count sit for a status.
struct Layout {
    x: f32,
    glyph: f32,
    spacing: f32,
    text_px: f32,
    label: String,
    count: usize,
}

fn layout(status: &Status, s: f32) -> Layout {
    let u = s / 32.0;
    let count = shown_count(status);
    let label = label_of(count);
    let text_px = if label.len() > 1 { 13.0 * u } else { 15.0 * u };
    let glyph = 11.0 * u;
    let spacing = 3.0 * u;
    let total = if count > 0 { glyph + spacing + width_of(&label, text_px) } else { glyph };
    Layout { x: (s - total) / 2.0, glyph, spacing, text_px, label, count }
}

fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// The group's glyph: the lamp, the check, the arc or the dim check. `draw` (0 to 1) draws the
/// ready check on stroke by stroke.
fn draw_glyph(pixmap: &mut Pixmap, status: &Status, l: &Layout, f: Frame, draw: f32) {
    let u = pixmap.width() as f32 / 32.0;
    let cy = 16.0 * u;
    let (x, glyph) = (l.x, l.glyph);
    match kind(status) {
        Kind::Needs => {
            // The red lamp, its glow breathing slowly.
            let g = f.glow.clamp(0.0, 1.0);
            let glow = PathBuilder::from_circle(x + glyph / 2.0, cy, (5.0 + 1.4 * g) * u).unwrap();
            pixmap.fill_path(&glow, &paint(with_alpha(hex(0xDA4941), 0.22 + 0.26 * g)), FillRule::Winding, Transform::identity(), None);
            let lamp = PathBuilder::from_circle(x + glyph / 2.0, cy, 4.0 * u).unwrap();
            let red = LinearGradient::new(
                Point::from_xy(0.0, cy - 4.0 * u),
                Point::from_xy(0.0, cy + 4.0 * u),
                vec![GradientStop::new(0.0, hex(0xF0695E)), GradientStop::new(1.0, hex(0xDA4941))],
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap();
            let mut p = Paint::default();
            p.shader = red;
            p.anti_alias = true;
            pixmap.fill_path(&lamp, &p, FillRule::Winding, Transform::identity(), None);
        }
        Kind::Ready => check(pixmap, x - 1.0 * u, cy - glyph / 2.0 - 1.0 * u, glyph + 2.0 * u, hex(0xF4F4F2), 3.0, draw),
        Kind::Running => {
            // The running arc: a quarter turn over a faint track, turning.
            let r = 4.2 * u;
            let (ccx, line) = (x + glyph / 2.0, 1.6 * u);
            let track = PathBuilder::from_circle(ccx, cy, r).unwrap();
            pixmap.stroke_path(&track, &paint(hex(0x3C444F)), &stroke(line), Transform::identity(), None);
            let mut arc = PathBuilder::new();
            arc.move_to(ccx, cy - r);
            let k = 0.5523 * r;
            arc.cubic_to(ccx + k, cy - r, ccx + r, cy - k, ccx + r, cy);
            let turn = Transform::from_rotate_at(f.spin.rem_euclid(1.0) * 360.0, ccx, cy);
            pixmap.stroke_path(&arc.finish().unwrap(), &paint(hex(0xF4F4F2)), &stroke(line), turn, None);
        }
        Kind::Idle => check(pixmap, x - 1.0 * u, cy - glyph / 2.0 - 1.0 * u, glyph + 2.0 * u, hex(0x8A8F96), 3.0, 1.0),
    }
}

fn draw_count(pixmap: &mut Pixmap, status: &Status, l: &Layout) {
    if l.count == 0 {
        return;
    }
    let u = pixmap.width() as f32 / 32.0;
    let color = if matches!(kind(status), Kind::Needs | Kind::Ready) { hex(0xF4F4F2) } else { hex(0xC4C4C8) };
    let cy = 16.0 * u;
    text(pixmap, &l.label, l.x + l.glyph + l.spacing, cy + l.text_px * 0.36, l.text_px, color);
}

/// Lays `layer` over `pixmap`, moved down by `dy`, faded to `opacity`, kept inside the key.
fn lay(pixmap: &mut Pixmap, layer: &Pixmap, dy: f32, opacity: f32, mask: &Mask) {
    if opacity <= 0.0 {
        return;
    }
    let paint = PixmapPaint { opacity: opacity.min(1.0), blend_mode: BlendMode::SourceOver, quality: FilterQuality::Bilinear };
    pixmap.draw_pixmap(0, 0, layer.as_ref(), &paint, Transform::from_translate(0.0, dy), Some(mask));
}

/// Renders the icon at rest as straight (not premultiplied) RGBA.
pub fn render(status: &Status, size: u32) -> Vec<u8> {
    render_frame(status, None, size, Frame::STILL)
}

/// Renders one frame of the icon as straight RGBA. While `f.change` is under 1 the picture moves
/// from `prev` to `status`: a new count rolls up over the old one, as the Mac pill's digits do,
/// and a new group slides up in its place, its check drawing itself.
pub fn render_frame(status: &Status, prev: Option<&Status>, size: u32, f: Frame) -> Vec<u8> {
    let mut pixmap = Pixmap::new(size, size).unwrap();
    let s = size as f32;
    let u = s / 32.0;

    // The pill's key: an edge, then the gradient inside it.
    let outer = rounded(0.5 * u, 3.0 * u, 31.0 * u, 26.0 * u, 13.0 * u);
    pixmap.fill_path(&outer, &paint(hex(0x303842)), FillRule::Winding, Transform::identity(), None);
    let inner = rounded(1.5 * u, 4.0 * u, 29.0 * u, 24.0 * u, 12.0 * u);
    let gradient = LinearGradient::new(
        Point::from_xy(0.0, 4.0 * u),
        Point::from_xy(0.0, 28.0 * u),
        vec![
            GradientStop::new(0.0, hex(0x262B31)),
            GradientStop::new(0.56, hex(0x1C2127)),
            GradientStop::new(1.0, hex(0x1F242A)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    )
    .unwrap();
    let mut fill = Paint::default();
    fill.shader = gradient;
    fill.anti_alias = true;
    pixmap.fill_path(&inner, &fill, FillRule::Winding, Transform::identity(), None);

    let now = layout(status, s);
    let e = ease_out(f.change);
    let moving = prev.filter(|p| f.change < 1.0 && (kind(p) != kind(status) || shown_count(p) != now.count));
    let mut mask = Mask::new(size, size).unwrap();
    mask.fill_path(&inner, FillRule::Winding, true, Transform::identity());
    let rise = 7.0 * u;

    match moving {
        None => {
            draw_glyph(&mut pixmap, status, &now, f, 1.0);
            draw_count(&mut pixmap, status, &now);
        }
        Some(p) => {
            let was = layout(p, s);
            let mut old = Pixmap::new(size, size).unwrap();
            let mut new = Pixmap::new(size, size).unwrap();
            // Same group and the same width: only the number rolls.
            let roll_only = kind(p) == kind(status) && was.label.len() == now.label.len() && was.count > 0 && now.count > 0;
            if roll_only {
                draw_glyph(&mut pixmap, status, &now, f, 1.0);
                draw_count(&mut old, p, &was);
                draw_count(&mut new, status, &now);
            } else {
                draw_glyph(&mut old, p, &was, f, 1.0);
                draw_count(&mut old, p, &was);
                draw_glyph(&mut new, status, &now, f, ease_out(f.change * 1.4 - 0.25));
                draw_count(&mut new, status, &now);
            }
            // Up when the number grows, down when it shrinks.
            let up = if roll_only && now.count < was.count { -1.0 } else { 1.0 };
            lay(&mut pixmap, &old, -rise * e * up, 1.0 - e * 1.3, &mask);
            lay(&mut pixmap, &new, rise * (1.0 - e) * up, e * 1.3, &mask);
        }
    }

    if status.warning {
        // A small amber triangle in the corner.
        let mut pb = PathBuilder::new();
        pb.move_to(26.0 * u, 0.5 * u);
        pb.line_to(31.5 * u, 10.0 * u);
        pb.line_to(20.5 * u, 10.0 * u);
        pb.close();
        let tri = pb.finish().unwrap();
        pixmap.stroke_path(&tri, &paint(hex(0x121519)), &stroke(2.0 * u), Transform::identity(), None);
        pixmap.fill_path(&tri, &paint(hex(0xF5C675)), FillRule::Winding, Transform::identity(), None);
    }

    pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_every_state() {
        for status in [
            Status::default(),
            Status { needs_you: 2, ready: 3, ..Default::default() },
            Status { ready: 12, ..Default::default() },
            Status { running: 1, warning: true, ..Default::default() },
        ] {
            let rgba = render(&status, 32);
            assert_eq!(rgba.len(), 32 * 32 * 4);
            assert!(rgba.chunks(4).any(|p| p[3] == 255));
        }
    }

    #[test]
    fn renders_every_frame_of_a_change() {
        let from = Status { running: 1, ..Default::default() };
        let to = Status { ready: 1, ..Default::default() };
        let end = render(&to, 32);
        for i in 0..=10 {
            let f = Frame { spin: i as f32 / 10.0, glow: 0.5, change: i as f32 / 10.0 };
            let rgba = render_frame(&to, Some(&from), 32, f);
            assert_eq!(rgba.len(), 32 * 32 * 4);
            if i == 10 {
                assert_eq!(rgba, end, "a finished change looks like the resting icon");
            }
        }
        // A count roll inside one group.
        let more = Status { ready: 2, ..Default::default() };
        let mid = render_frame(&more, Some(&to), 32, Frame { change: 0.5, ..Frame::STILL });
        assert_ne!(mid, render(&more, 32));
    }
}

#[cfg(test)]
mod preview {
    /// `WATCHER_ICON_PREVIEW=dir cargo test -p watcher preview` writes the icons as raw RGBA.
    #[test]
    fn preview() {
        let Some(dir) = std::env::var_os("WATCHER_ICON_PREVIEW") else { return };
        let states = [
            ("idle", super::Status::default()),
            ("needs", super::Status { needs_you: 2, ready: 3, ..Default::default() }),
            ("ready", super::Status { ready: 12, ..Default::default() }),
            ("running", super::Status { running: 1, warning: true, ..Default::default() }),
        ];
        for (name, s) in states {
            std::fs::write(std::path::Path::new(&dir).join(format!("{name}.rgba")), super::render(&s, 64)).unwrap();
        }
        // The animations, eight frames each.
        use super::{Frame, Status};
        let running = Status { running: 2, ..Default::default() };
        let needs = Status { needs_you: 1, ..Default::default() };
        let ready = Status { ready: 1, ..Default::default() };
        let more = Status { ready: 2, ..Default::default() };
        for i in 0..8 {
            let t = i as f32 / 7.0;
            let frames = [
                ("spin", super::render_frame(&running, None, 64, Frame { spin: t / 4.0, ..Frame::STILL })),
                ("glow", super::render_frame(&needs, None, 64, Frame { glow: t, ..Frame::STILL })),
                ("done", super::render_frame(&ready, Some(&running), 64, Frame { change: t, ..Frame::STILL })),
                ("roll", super::render_frame(&more, Some(&ready), 64, Frame { change: t, ..Frame::STILL })),
            ];
            for (name, rgba) in frames {
                std::fs::write(std::path::Path::new(&dir).join(format!("{name}-{i}.rgba")), rgba).unwrap();
            }
        }
    }
}
