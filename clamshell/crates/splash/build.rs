//! Rasterises the logo (archlinux-logo.svg) at the size it is shown, upright, into its coverage: one
//! byte a pixel, row by row (`logo.alpha` in OUT_DIR), with its size (`logo.rs`). The program colours
//! it and turns it for the screen.

use std::path::PathBuf;

/// The logo's height and width on the screen, in pixels (its SVG is square).
const SIZE: u32 = 240;

fn main() -> Result<(), String> {
    let svg = "archlinux-logo.svg";
    println!("cargo::rerun-if-changed={svg}");
    let data = std::fs::read(svg).map_err(|e| format!("{svg}: {e}"))?;
    let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).map_err(|e| format!("{svg}: {e}"))?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(SIZE, SIZE).ok_or("an empty logo")?;
    let scale = SIZE as f32 / tree.size().width().max(tree.size().height());
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    let alpha: Vec<u8> = pixmap.pixels().iter().map(|p| p.alpha()).collect();
    let out = PathBuf::from(std::env::var("OUT_DIR").map_err(|e| format!("OUT_DIR: {e}"))?);
    std::fs::write(out.join("logo.alpha"), alpha).map_err(|e| format!("logo.alpha: {e}"))?;
    std::fs::write(out.join("logo.rs"), format!("const LOGO_WIDTH: usize = {SIZE};\nconst LOGO_HEIGHT: usize = {SIZE};\n"))
        .map_err(|e| format!("logo.rs: {e}"))?;
    Ok(())
}
