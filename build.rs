use std::fs;
use std::io::Write;

fn main() {
    generate_icon();
    let _ = embed_resource::compile("app.rc", embed_resource::NONE);

    // MinGW links its own default manifest via the GCC "endfile" spec, which
    // collides with ours ("multiple non-default manifests"). Override the spec
    // so only our manifest (DPI, Common Controls v6, longPathAware) is linked.
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    let specs_path = std::path::Path::new(&out_dir).join("no-default-manifest.specs");
    let specs = concat!(
        "*endfile:\n",
        "%{mdaz-ftz:crtfastmath.o%s;Ofast|ffast-math|funsafe-math-optimizations:%{!shared:%{!mno-daz-ftz:crtfastmath.o%s}}} ",
        "%{fvtable-verify=none:%s;fvtable-verify=preinit:vtv_end.o%s;fvtable-verify=std:vtv_end.o%s} ",
        "crtend.o%s\n"
    );
    std::fs::write(&specs_path, specs).expect("write specs");
    println!(
        "cargo:rustc-link-arg=-specs={}",
        specs_path.to_string_lossy().replace('\\', "/")
    );

    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=assets/icon.ico");
}

fn inside_round_rect(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> bool {
    if x < x0 || x > x1 || y < y0 || y > y1 {
        return false;
    }
    fn axis(v: f32, a: f32, b: f32, r: f32) -> f32 {
        let lo = a + r;
        let hi = b - r;
        if hi < lo {
            (a + b) / 2.0
        } else if v < lo {
            lo
        } else if v > hi {
            hi
        } else {
            v
        }
    }
    let nx = axis(x, x0, x1, r);
    let ny = axis(y, y0, y1, r);
    let dx = x - nx;
    let dy = y - ny;
    dx * dx + dy * dy <= r * r + 0.01
}

fn render_png(size: u32) -> Vec<u8> {
    let ss = 4usize;
    let w = size as usize * ss;
    let mut px = vec![0u8; w * w * 4];

    let bg = (0x26u8, 0x26u8, 0x2Au8);
    let white = (0xF5u8, 0xF5u8, 0xF7u8);

    let radius = w as f32 * 0.23;
    for y in 0..w {
        for x in 0..w {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            if inside_round_rect(fx, fy, 0.0, 0.0, w as f32, w as f32, radius) {
                let i = (y * w + x) * 4;
                px[i] = bg.2;
                px[i + 1] = bg.1;
                px[i + 2] = bg.0;
                px[i + 3] = 255;
            }
        }
    }

    let bars = 5usize;
    let bw = w as f32 * 0.075;
    let gap = w as f32 * 0.065;
    let total = bars as f32 * bw + (bars - 1) as f32 * gap;
    let x0 = (w as f32 - total) / 2.0;
    let heights = [0.34f32, 0.58, 0.78, 0.53, 0.31];
    for i in 0..bars {
        let h = heights[i] * w as f32;
        let bx = x0 + i as f32 * (bw + gap);
        let by = (w as f32 - h) / 2.0;
        let r = bw / 2.0;
        for y in 0..w {
            for x in 0..w {
                let fx = x as f32 + 0.5;
                let fy = y as f32 + 0.5;
                if inside_round_rect(fx, fy, bx, by, bx + bw, by + h, r) {
                    let idx = (y * w + x) * 4;
                    px[idx] = white.2;
                    px[idx + 1] = white.1;
                    px[idx + 2] = white.0;
                    px[idx + 3] = 255;
                }
            }
        }
    }

    let out_w = size as usize;
    let mut out = vec![0u8; out_w * out_w * 4];
    let n = (ss * ss) as u32;
    for y in 0..out_w {
        for x in 0..out_w {
            let mut acc = [0u32; 4];
            for dy in 0..ss {
                for dx in 0..ss {
                    let sx = x * ss + dx;
                    let sy = y * ss + dy;
                    let idx = (sy * w + sx) * 4;
                    for c in 0..4 {
                        acc[c] += px[idx + c] as u32;
                    }
                }
            }
            let idx = (y * out_w + x) * 4;
            for c in 0..4 {
                out[idx + c] = (acc[c] / n) as u8;
            }
        }
    }

    let mut buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut buf, out_w as u32, out_w as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("png header");
        writer.write_image_data(&out).expect("png data");
    }
    buf
}

fn generate_icon() {
    let sizes = [16u32, 20, 24, 32, 48, 64, 256];
    let images: Vec<Vec<u8>> = sizes.iter().map(|&s| render_png(s)).collect();

    let mut ico: Vec<u8> = Vec::new();
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset: u32 = 6 + 16 * sizes.len() as u32;
    for (i, &s) in sizes.iter().enumerate() {
        let data_len = images[i].len() as u32;
        ico.push(if s >= 256 { 0 } else { s as u8 });
        ico.push(if s >= 256 { 0 } else { s as u8 });
        ico.push(0);
        ico.push(0);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&data_len.to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += data_len;
    }
    for img in &images {
        ico.extend_from_slice(img);
    }
    fs::create_dir_all("assets").expect("assets dir");
    let mut f = fs::File::create("assets/icon.ico").expect("icon.ico");
    f.write_all(&ico).expect("write icon");
}
