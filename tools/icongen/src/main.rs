//! Rasterizes the app SVG into PNGs, a multi-size .ico and a raw RGBA window icon.
//! Usage: icongen <logo.svg> <out_dir> [small.svg]   (small.svg used for sizes <= 32)

use resvg::{tiny_skia, usvg};
use std::path::{Path, PathBuf};

const SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];
const WINDOW_ICON: u32 = 64;

fn load(path: &Path) -> usvg::Tree {
    let data = std::fs::read(path).expect("read svg");
    usvg::Tree::from_data(&data, &usvg::Options::default(), &usvg::Resolvers::default()).expect("parse svg")
}

fn render(tree: &usvg::Tree, size: u32) -> tiny_skia::Pixmap {
    let mut pm = tiny_skia::Pixmap::new(size, size).unwrap();
    let s = size as f32 / tree.size().width();
    resvg::render(tree, tiny_skia::Transform::from_scale(s, s), &mut pm.as_mut());
    pm
}

/// Straight (non-premultiplied) RGBA.
fn rgba(pm: &tiny_skia::Pixmap) -> Vec<u8> {
    pm.pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let big = load(Path::new(&args[1]));
    let out = PathBuf::from(&args[2]);
    let small = args.get(3).map(|p| load(Path::new(p)));
    std::fs::create_dir_all(&out).unwrap();

    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    let mut previews = Vec::new();
    for size in SIZES {
        let tree = match &small {
            Some(t) if size <= 32 => t,
            _ => &big,
        };
        let pm = render(tree, size);
        pm.save_png(out.join(format!("icon_{size}.png"))).unwrap();
        let img = ico::IconImage::from_rgba_data(size, size, rgba(&pm));
        dir.add_entry(ico::IconDirEntry::encode(&img).unwrap());
        if size == WINDOW_ICON {
            std::fs::write(out.join(format!("icon_{size}.rgba")), rgba(&pm)).unwrap();
        }
        previews.push(pm);
    }
    dir.write(std::fs::File::create(out.join("app.ico")).unwrap()).unwrap();

    // Preview strip: each size at native resolution and upscaled (nearest) to 96px,
    // on the dark (taskbar) background.
    let (w, h) = (SIZES.len() as u32 * 110 + 10, 230);
    let mut strip = tiny_skia::Pixmap::new(w, h).unwrap();
    strip.fill(tiny_skia::Color::from_rgba8(0x20, 0x20, 0x20, 255));
    for (i, pm) in previews.iter().enumerate() {
        let x = 10 + i as i32 * 110;
        strip.draw_pixmap(x, 10, pm.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
        let s = 96.0 / pm.width() as f32;
        let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Nearest, ..Default::default() };
        strip.draw_pixmap(0, 0, pm.as_ref(), &paint, tiny_skia::Transform::from_row(s, 0.0, 0.0, s, x as f32, 124.0), None);
    }
    strip.save_png(out.join("preview.png")).unwrap();
    println!("ok: {}", out.display());
}
