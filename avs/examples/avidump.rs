//! Decode an AVI with the crate's demuxer/codecs and dump every frame as
//! packed RGB24 — for diffing against a reference decoder:
//!
//!   ffmpeg -i clip.avi -pix_fmt rgb24 -f rawvideo ref.rgb
//!   cargo run -p avs --example avidump -- clip.avi ours.rgb
//!   cmp ref.rgb ours.rgb

use std::io::Write;

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(inp), Some(out)) = (args.next(), args.next()) else {
        eprintln!("usage: avidump <clip.avi> <out.rgb>");
        std::process::exit(2);
    };
    let mut video = avs::avi::AviVideo::open(std::path::Path::new(&inp))
        .expect("failed to open/demux (unsupported codec?)");
    let mut f = std::io::BufWriter::new(std::fs::File::create(&out).expect("create output"));
    let (w, h, n) = (video.w, video.h, video.len());
    for i in 0..n {
        let px = video.frame(i);
        let mut row = Vec::with_capacity(w * h * 3);
        for &p in px {
            row.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        }
        f.write_all(&row).expect("write");
    }
    println!("{inp}: {w}x{h}, {n} frames -> {out}");
}
