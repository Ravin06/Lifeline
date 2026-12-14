// Renders the tray icon states to raw RGBA files for the README.
// Build: rustc -O tools/icons.rs -o target/icons && target/icons <out_dir>
#[allow(dead_code)]
mod art {
    include!("../src/art.rs");
}
use art::{palette, Glyph};

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let size = 128;
    let states = [
        ("online", palette::ONLINE, Glyph::Pulse, None),
        ("limited", palette::LIMITED, Glyph::Pulse, None),
        ("reviving", palette::REVIVING, Glyph::Pulse, Some(0.55)),
        ("offline", palette::OFFLINE, Glyph::Flatline, None),
        ("paused", palette::PAUSED, Glyph::Paused, None),
    ];
    for (name, c, g, sweep) in states {
        std::fs::write(format!("{out}/{name}.rgba"), art::render(size, c, g, sweep)).unwrap();
    }
}
