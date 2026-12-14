// Generates the .exe icon from the same art used for the tray icon, and embeds
// it (plus version info) into the Windows executable.

#[allow(dead_code)]
mod art {
    include!("src/art.rs");
}

fn main() {
    // The app window's UI is compiled into the .exe from ui/dist/index.html.
    if !std::path::Path::new("ui/dist/index.html").exists() {
        panic!("\n\nui/dist/index.html is missing. Build the UI first:\n    cd ui && pnpm install && pnpm build\n\n");
    }
    println!("cargo:rerun-if-changed=ui/dist/index.html");
    println!("cargo:rerun-if-changed=src/art.rs");
    println!("cargo:rerun-if-changed=build.rs");

    let out = std::env::var("OUT_DIR").unwrap();
    let ico_path = std::path::Path::new(&out).join("lifeline.ico");

    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for size in [16u32, 24, 32, 48, 64, 128, 256] {
        let rgba = art::render(size, art::palette::ONLINE, art::Glyph::Pulse, None);
        let img = ico::IconImage::from_rgba_data(size, size, rgba);
        dir.add_entry(ico::IconDirEntry::encode(&img).unwrap());
    }
    dir.write(std::fs::File::create(&ico_path).unwrap()).unwrap();

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon(ico_path.to_str().unwrap());
        res.set("FileDescription", "Lifeline network watchdog");
        res.set("ProductName", "Lifeline");
        res.compile().expect("failed to embed Windows resources");
    }
}
