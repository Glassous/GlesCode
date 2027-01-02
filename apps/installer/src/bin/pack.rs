use std::fs;
use std::io::Seek;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use gles_installer_core::{pack_directory_to_file, write_overlay_trailer};

fn main() -> Result<()> {
    let mut stub: Option<PathBuf> = None;
    let mut stage: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut level: i32 = 22;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--stub" => stub = args.next().map(PathBuf::from),
            "--stage" => stage = args.next().map(PathBuf::from),
            "--out" => out = args.next().map(PathBuf::from),
            "--level" => {
                let raw = args.next().context("缺少 --level 数值")?;
                level = raw.parse().context("无效的压缩级别")?;
            }
            other => bail!("未知参数：{other}"),
        }
    }

    let stub = stub.context("缺少 --stub 参数")?;
    let stage = stage.context("缺少 --stage 参数")?;
    let out = out.context("缺少 --out 参数")?;

    let started = Instant::now();
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(&stub, &out)
        .with_context(|| format!("复制安装器壳体失败: {} -> {}", stub.display(), out.display()))?;

    let mut out_file = fs::OpenOptions::new().read(true).write(true).open(&out)?;
    let stub_bytes = out_file.seek(std::io::SeekFrom::End(0))?;

    let stats = pack_directory_to_file(&stage, &mut out_file, level, true)?;
    write_overlay_trailer(&mut out_file, stub_bytes, stats.archive_bytes)?;
    let final_bytes = out_file.seek(std::io::SeekFrom::End(0))?;

    let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
    let ratio = if stats.raw_bytes > 0 {
        stats.archive_bytes as f64 * 100.0 / stats.raw_bytes as f64
    } else {
        0.0
    };
    println!(
        "gles-pack: {} files, raw={:.2} MB -> payload={:.2} MB ({:.1}%), stub={:.2} MB, setup={:.2} MB in {:.2}s (BCJ+Zstd L{})",
        stats.file_count,
        mb(stats.raw_bytes),
        mb(stats.archive_bytes),
        ratio,
        mb(stub_bytes),
        mb(final_bytes),
        started.elapsed().as_secs_f64(),
        level
    );
    Ok(())
}
