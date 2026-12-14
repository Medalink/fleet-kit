use std::io::{self, Read as _, Write as _};

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let side = args
        .next()
        .and_then(|arg| arg.parse::<u32>().ok())
        .filter(|side| *side > 0)
        .ok_or_else(|| io::Error::other("Supply the maximum thumbnail side, then image paths."))?;
    let mut out = io::stdout().lock();
    for path in args {
        let mut head = Vec::new();
        std::fs::File::open(&path)?
            .take(1 << 20)
            .read_to_end(&mut head)?;
        let (w, h) = fleet_media::dimensions(&head)
            .filter(|&(w, h)| fleet_media::within_pixels(w, h, u64::MAX))
            .ok_or_else(|| io::Error::other(format!("No image size in the first MiB of {path}")))?;
        let (tw, th) = fleet_media::fit_long_edge(w, h, side);
        writeln!(out, "{path} {w}x{h} -> {tw}x{th}")?;
    }
    Ok(())
}
