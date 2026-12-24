//! The tray icon. A port of `StatusPill.swift` squeezed into a square, because Linux and Windows
//! trays only show square icons: the pill's dark key with the most urgent group and its count.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use tiny_skia::*;

static MONO: &[u8] = include_bytes!("../../ui/fonts/SpaceMono-Regular.ttf");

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

/// The check from `Theme.swift`, drawn in a `size` square at (x, y).
fn check(pixmap: &mut Pixmap, x: f32, y: f32, size: f32, color: Color, weight: f32) {
    let u = size / 24.0;
    let mut pb = PathBuilder::new();
    pb.move_to(x + 5.0 * u, y + 12.0 * u);
    pb.line_to(x + 9.0 * u, y + 16.0 * u);
    pb.line_to(x + 19.0 * u, y + 6.0 * u);
    pixmap.stroke_path(&pb.finish().unwrap(), &paint(color), &stroke(weight * u), Transform::identity(), None);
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

/// Renders the icon as straight (not premultiplied) RGBA.
pub fn render(status: &Status, size: u32) -> Vec<u8> {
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

    let bright = hex(0xF4F4F2);
    let dim = hex(0xC4C4C8);
    let (count, color) = if status.needs_you > 0 {
        (status.needs_you, bright)
    } else if status.ready > 0 {
        (status.ready, bright)
    } else if status.running > 0 {
        (status.running, dim)
    } else {
        (0, dim)
    };
    let label = if count > 99 { "99".to_string() } else { count.to_string() };
    let text_px = if label.len() > 1 { 13.0 * u } else { 15.0 * u };
    let glyph = 11.0 * u;
    let spacing = 3.0 * u;
    let total = if count > 0 { glyph + spacing + width_of(&label, text_px) } else { glyph };
    let x = (s - total) / 2.0;
    let cy = 16.0 * u;

    if status.needs_you > 0 {
        // The red lamp with its glow.
        let glow = PathBuilder::from_circle(x + glyph / 2.0, cy, 5.5 * u).unwrap();
        pixmap.fill_path(&glow, &paint(with_alpha(hex(0xDA4941), 0.35)), FillRule::Winding, Transform::identity(), None);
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
    } else if status.ready > 0 {
        check(&mut pixmap, x - 1.0 * u, cy - glyph / 2.0 - 1.0 * u, glyph + 2.0 * u, bright, 3.0);
    } else if status.running > 0 {
        // The running arc: a quarter turn over a faint track.
        let r = 4.2 * u;
        let (ccx, line) = (x + glyph / 2.0, 1.6 * u);
        let track = PathBuilder::from_circle(ccx, cy, r).unwrap();
        pixmap.stroke_path(&track, &paint(hex(0x3C444F)), &stroke(line), Transform::identity(), None);
        let mut arc = PathBuilder::new();
        arc.move_to(ccx, cy - r);
        // A quarter circle clockwise from the top.
        let k = 0.5523 * r;
        arc.cubic_to(ccx + k, cy - r, ccx + r, cy - k, ccx + r, cy);
        pixmap.stroke_path(&arc.finish().unwrap(), &paint(bright), &stroke(line), Transform::identity(), None);
    } else {
        check(&mut pixmap, x - 1.0 * u, cy - glyph / 2.0 - 1.0 * u, glyph + 2.0 * u, hex(0x8A8F96), 3.0);
    }
    if count > 0 {
        text(&mut pixmap, &label, x + glyph + spacing, cy + text_px * 0.36, text_px, color);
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
    }
}
