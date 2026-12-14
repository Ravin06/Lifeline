// Procedural icon art for Lifeline.
//
// Pure std, no dependencies: this file is also `include!`d by build.rs to
// generate the .exe icon, so the tray icon and the app icon share one design.
//
// The motif is a heartbeat (ECG) line on a glowing disc. The disc colour shows
// the state, and the line changes shape: a pulse when alive, a broken flat line
// when offline, a pulse that sweeps when reviving, pause bars when paused.

#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Glyph {
    Pulse,
    Flatline,
    Paused,
}

#[derive(Clone, Copy)]
pub struct Rgb(pub f32, pub f32, pub f32);

#[allow(dead_code)]
pub mod palette {
    use super::Rgb;
    pub const ONLINE: Rgb = Rgb(0.063, 0.725, 0.506); // emerald  #10B981
    pub const LIMITED: Rgb = Rgb(0.961, 0.620, 0.043); // amber    #F59E0B
    pub const OFFLINE: Rgb = Rgb(0.937, 0.267, 0.267); // red      #EF4444
    pub const REVIVING: Rgb = Rgb(0.545, 0.361, 0.965); // violet   #8B5CF6
    pub const PAUSED: Rgb = Rgb(0.392, 0.455, 0.545); // slate    #64748B
    pub const STARTING: Rgb = Rgb(0.231, 0.510, 0.965); // blue     #3B82F6
}

const PULSE: [(f32, f32); 8] = [
    (0.15, 0.54),
    (0.35, 0.54),
    (0.43, 0.30),
    (0.53, 0.76),
    (0.61, 0.44),
    (0.67, 0.54),
    (0.85, 0.54),
    (0.85, 0.54),
];

fn seg_dist(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    // Returns (distance to segment, position along segment 0..1).
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 { 0.0 } else { (((px - a.0) * dx + (py - a.1) * dy) / len2).clamp(0.0, 1.0) };
    let (cx, cy) = (a.0 + t * dx, a.1 + t * dy);
    (((px - cx).powi(2) + (py - cy).powi(2)).sqrt(), t)
}

/// Distance from a point to the glyph's strokes, plus how far along the
/// stroke (0..1, left to right) the nearest point lies.
fn glyph_dist(g: Glyph, x: f32, y: f32) -> (f32, f32) {
    match g {
        Glyph::Pulse => {
            let mut best = (f32::MAX, 0.0);
            for w in PULSE.windows(2) {
                let (d, t) = seg_dist(x, y, w[0], w[1]);
                if d < best.0 {
                    let along = (w[0].0 + t * (w[1].0 - w[0].0) - 0.15) / 0.70;
                    best = (d, along);
                }
            }
            best
        }
        Glyph::Flatline => {
            let (a, _) = seg_dist(x, y, (0.17, 0.54), (0.40, 0.54));
            let (b, _) = seg_dist(x, y, (0.60, 0.54), (0.83, 0.54));
            // A small "spark" tick between the broken halves.
            let (c, _) = seg_dist(x, y, (0.47, 0.44), (0.53, 0.64));
            (a.min(b).min(c), (x - 0.15) / 0.70)
        }
        Glyph::Paused => {
            let (a, _) = seg_dist(x, y, (0.41, 0.33), (0.41, 0.71));
            let (b, _) = seg_dist(x, y, (0.59, 0.33), (0.59, 0.71));
            (a.min(b), 0.5)
        }
    }
}

/// Render an RGBA icon.
/// `sweep`: when Some(p), the stroke is bright near position p (0..1) and
/// dimmer elsewhere: used to animate the "reviving" state.
pub fn render(size: u32, color: Rgb, glyph: Glyph, sweep: Option<f32>) -> Vec<u8> {
    const SS: u32 = 4; // supersampling per axis
    let n = size as f32;
    let stroke = if size <= 20 { 0.085 } else { 0.068 };
    let mut out = vec![0u8; (size * size * 4) as usize];

    for py in 0..size {
        for px in 0..size {
            let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = (px as f32 + (sx as f32 + 0.5) / SS as f32) / n;
                    let y = (py as f32 + (sy as f32 + 0.5) / SS as f32) / n;
                    let (dx, dy) = (x - 0.5, y - 0.5);
                    let rad = (dx * dx + dy * dy).sqrt();
                    if rad > 0.485 {
                        continue;
                    }
                    // Disc: radial gradient, lighter at the top-left.
                    let light = 1.0 + 0.28 * (1.0 - ((x - 0.32).powi(2) + (y - 0.25).powi(2)).sqrt() * 1.6).max(0.0);
                    let rim = if rad > 0.445 { 0.82 } else { 1.0 };
                    let mut c = (
                        (color.0 * light * rim).min(1.0),
                        (color.1 * light * rim).min(1.0),
                        (color.2 * light * rim).min(1.0),
                    );
                    // Stroke.
                    let (d, along) = glyph_dist(glyph, x, y);
                    if d < stroke / 2.0 {
                        let k = match sweep {
                            None => 1.0,
                            Some(p) => {
                                let dist = (along - p).abs();
                                (1.0 - dist * 2.2).clamp(0.35, 1.0)
                            }
                        };
                        c = (c.0 + (1.0 - c.0) * k, c.1 + (1.0 - c.1) * k, c.2 + (1.0 - c.2) * k);
                    }
                    r += c.0;
                    g += c.1;
                    b += c.2;
                    a += 1.0;
                }
            }
            let i = ((py * size + px) * 4) as usize;
            if a > 0.0 {
                let total = (SS * SS) as f32;
                out[i] = (r / a * 255.0).round() as u8;
                out[i + 1] = (g / a * 255.0).round() as u8;
                out[i + 2] = (b / a * 255.0).round() as u8;
                out[i + 3] = (a / total * 255.0).round() as u8;
            }
        }
    }
    out
}
