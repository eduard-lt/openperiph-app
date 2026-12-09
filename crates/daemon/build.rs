//! Rasterise the few Lucide glyphs the on-screen overlay draws (device kinds
//! and the charging bolt) into alpha masks, so the service carries no SVG
//! renderer at run time.

use std::path::Path;

pub const GLYPH: u32 = 48;
const NAMES: [&str; 6] = ["mouse", "keyboard", "headphones", "monitor", "cpu", "zap"];

include!("../../packaging/windows/winres.rs");

fn main() {
    windows_resources("openperiphd", "OpenPeriph service");
    let icons = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/icons");
    let mut out = Vec::new();
    for name in NAMES {
        let path = icons.join(format!("{name}.svg"));
        println!("cargo:rerun-if-changed={}", path.display());
        let svg = std::fs::read(&path).expect("icon");
        let tree = resvg::usvg::Tree::from_data(&svg, &Default::default()).expect("svg");
        let mut pixmap = resvg::tiny_skia::Pixmap::new(GLYPH, GLYPH).unwrap();
        let s = GLYPH as f32 / tree.size().width();
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(s, s),
            &mut pixmap.as_mut(),
        );
        out.extend(pixmap.pixels().iter().map(|p| p.alpha()));
    }
    let dest = Path::new(&std::env::var("OUT_DIR").unwrap()).join("glyphs.bin");
    std::fs::write(dest, out).unwrap();
}
