// Turns logo.svg into an .ico and embeds it in the program as icon 1.
use resvg::{tiny_skia, usvg};

fn main() {
    println!("cargo:rerun-if-changed=logo.svg");
    let svg = std::fs::read("logo.svg")
        .expect("logo.svg is missing: save https://eonacat.com/images/logo.svg next to Cargo.toml");
    let mut opt = usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_data(&svg, &opt).expect("logo.svg is not a valid SVG");

    let sizes = [16u32, 24, 32, 48, 64, 256];
    let images: Vec<Vec<u8>> = sizes.iter().map(|&s| {
        let mut map = tiny_skia::Pixmap::new(s, s).unwrap();
        let (w, h) = (tree.size().width(), tree.size().height());
        let k = s as f32 / w.max(h);
        let t = tiny_skia::Transform::from_scale(k, k)
            .post_translate((s as f32 - w * k) / 2.0, (s as f32 - h * k) / 2.0);
        resvg::render(&tree, t, &mut map.as_mut());
        map.encode_png().unwrap()
    }).collect();

    palette(&tree);
    corner(&tree);

    // ICO: header, one 16-byte entry per image, then the PNG data
    let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut offset = 6 + 16 * sizes.len();
    for (&s, png) in sizes.iter().zip(&images) {
        let side = (s % 256) as u8;
        ico.extend([side, side, 0, 0, 1, 0, 32, 0]);
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend((offset as u32).to_le_bytes());
        offset += png.len();
    }
    ico.extend(images.concat());
    let out = std::env::var("OUT_DIR").unwrap() + "/logo.ico";
    std::fs::write(&out, ico).unwrap();
    winresource::WindowsResource::new().set_icon(&out).compile().unwrap();
}

/// Pre-draws the corner logo: 104 px, placed on a 131x129 canvas that sits flush
/// in the screen corner. Stored as premultiplied BGRA, as Windows wants it.
fn corner(tree: &usvg::Tree) {
    let mut map = tiny_skia::Pixmap::new(131, 129).unwrap();
    let k = 104.0 / tree.size().width().max(tree.size().height());
    let t = tiny_skia::Transform::from_scale(k, k).post_translate(9.5, 8.5);
    resvg::render(tree, t, &mut map.as_mut());
    let mut bgra = map.take();
    for p in bgra.chunks_mut(4) {
        p.swap(0, 2);
    }
    let out = std::env::var("OUT_DIR").unwrap() + "/corner.bgra";
    std::fs::write(out, bgra).unwrap();
}

/// Takes the overlay colours from the logo: its most prominent vivid colour,
/// lightened if needed to stay readable, on a very dark shade of the same.
fn palette(tree: &usvg::Tree) {
    let mut map = tiny_skia::Pixmap::new(128, 128).unwrap();
    let size = tree.size().width().max(tree.size().height());
    resvg::render(tree, tiny_skia::Transform::from_scale(128.0 / size, 128.0 / size), &mut map.as_mut());

    let mut buckets = std::collections::HashMap::new();
    for p in map.data().chunks(4).filter(|p| p[3] > 200) {
        let vivid = (p[..3].iter().max().unwrap() - p[..3].iter().min().unwrap()) as u64;
        let b = buckets.entry((p[0] >> 5, p[1] >> 5, p[2] >> 5)).or_insert([0u64; 4]);
        for i in 0..3 {
            b[i] += p[i] as u64 * vivid;
        }
        b[3] += vivid;
    }
    // A black and white logo has no vivid colour: fall back to light grey.
    let mut c = buckets.values().max_by_key(|b| b[3]).filter(|b| b[3] > 0)
        .map_or([220.0f32; 3], |b| [0, 1, 2].map(|i| (b[i] / b[3]) as f32));
    while 0.21 * c[0] + 0.72 * c[1] + 0.07 * c[2] < 140.0 {
        c = c.map(|v| v + (255.0 - v) * 0.1);
    }
    let accent = c.map(|v| v as u32);
    let back = c.map(|v| (v * 0.12) as u32);
    let bgr = |x: [u32; 3]| x[0] | x[1] << 8 | x[2] << 16;
    let out = std::env::var("OUT_DIR").unwrap() + "/palette.rs";
    let code = format!("pub const ACCENT: u32 = {};\npub const BACKGROUND: u32 = {};\n", bgr(accent), bgr(back));
    std::fs::write(out, code).unwrap();
    // The setup window reads this one.
    let text = format!("{},{},{}\n{},{},{}\n", accent[0], accent[1], accent[2], back[0], back[1], back[2]);
    std::fs::write("palette.txt", text).unwrap();
}
