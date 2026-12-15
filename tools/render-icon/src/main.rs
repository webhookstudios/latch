//! Renders the app's SVG icon for packaging:
//!   render-icon <in.svg> <out.png> <size>       one PNG
//!   render-icon <in.svg> <out_dir> all          PNGs at every size plus a Windows .ico
use image::codecs::ico::{IcoEncoder, IcoFrame};

fn render(tree: &resvg::usvg::Tree, size: u32) -> resvg::tiny_skia::Pixmap {
    let mut pix = resvg::tiny_skia::Pixmap::new(size, size).unwrap();
    let s = size as f32 / tree.size().width().max(tree.size().height());
    resvg::render(
        tree,
        resvg::tiny_skia::Transform::from_scale(s, s),
        &mut pix.as_mut(),
    );
    pix
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data = std::fs::read(&a[1]).unwrap();
    let tree = resvg::usvg::Tree::from_data(&data, &Default::default()).unwrap();
    if a[3] != "all" {
        render(&tree, a[3].parse().unwrap()).save_png(&a[2]).unwrap();
        return;
    }
    let dir = std::path::Path::new(&a[2]);
    std::fs::create_dir_all(dir).unwrap();
    for size in [32, 64, 128, 256, 512, 1024] {
        render(&tree, size)
            .save_png(dir.join(format!("{size}x{size}.png")))
            .unwrap();
    }
    let frames: Vec<IcoFrame> = [16u32, 24, 32, 48, 64, 256]
        .iter()
        .map(|&s| {
            IcoFrame::with_encoded(
                render(&tree, s).encode_png().unwrap(),
                s,
                s,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap()
        })
        .collect();
    IcoEncoder::new(std::fs::File::create(dir.join("latch.ico")).unwrap())
        .encode_images(&frames)
        .unwrap();
}
