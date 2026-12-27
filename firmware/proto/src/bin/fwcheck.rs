//! fwcheck — parse a RAM image file and print its layout (verification
//! for tools/build_fw_image.py output).
//!
//! usage: cargo run --bin fwcheck -- <image.bin>

use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: fwcheck <image.bin>");
        return ExitCode::from(2);
    };
    let file = match std::fs::read(&path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("read {path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let img = match mt7927_fwproto::image::parse(&file) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("parse {path}: {e:?}");
            return ExitCode::FAILURE;
        }
    };
    println!("file: {path} ({} bytes)", file.len());
    println!(
        "trailer: chip={:#04x} eco={} n_region={} fmt_v{} flag={:#x} \
         fw_ver={:?} build={:?} crc={:#010x}",
        img.trailer.chip_id,
        img.trailer.eco_code,
        img.trailer.n_region,
        img.trailer.format_ver,
        img.trailer.format_flag,
        String::from_utf8_lossy(&img.trailer.fw_ver),
        String::from_utf8_lossy(&img.trailer.build_date),
        img.trailer.crc,
    );
    println!(
        "marker: {} bytes {:?}",
        img.marker.len(),
        String::from_utf8_lossy(&img.marker)
    );
    let mut off = 0usize;
    for (i, r) in img.regions.iter().enumerate() {
        println!(
            "region[{i}]: addr={addr:#010x} len={len:#x} feat={feat:#04x} \
             type={t} data@[{off:#x}]",
            addr = r.addr,
            len = r.len,
            feat = r.feature_set,
            t = r.rtype,
            off = off,
        );
        off += r.len as usize;
    }
    println!(
        "data_len={:#x} (file data area matches: {})",
        img.data_len,
        off == img.data_len
    );
    ExitCode::SUCCESS
}
