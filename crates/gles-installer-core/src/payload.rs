use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::bcj::BcjX86Filter;

pub const ARCHIVE_MAGIC: &[u8; 4] = b"GLPK";
pub const ARCHIVE_VERSION: u32 = 1;
pub const OVERLAY_MAGIC: &[u8; 8] = b"GLESOVL1";
pub const OVERLAY_TRAILER_LEN: u64 = 24;

const FLAG_BCJ_X86: u8 = 1 << 0;
const FLAG_IS_DIR: u8 = 1 << 1;

const IO_BUF_SIZE: usize = 1024 * 1024;
const CHUNK_SIZE: usize = 256 * 1024;

/// 严格拒绝路径穿越、绝对路径、盘符、以及 Windows 尾部空格/句点别名。
pub fn safe_zip_rel(name: &str) -> Result<PathBuf> {
    let norm = name.replace('\\', "/");
    if norm.is_empty() || norm.starts_with('/') || norm.contains(':') {
        bail!("不安全的压缩包路径：{name}");
    }
    let trimmed = norm.trim_end_matches('/');
    if trimmed.is_empty() {
        bail!("不安全的压缩包路径：{name}");
    }
    let mut out = PathBuf::new();
    for part in trimmed.split('/') {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.trim_end_matches(['.', ' ']) != part
        {
            bail!("不安全的压缩包路径：{name}");
        }
        out.push(part);
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct ArchiveEntry {
    pub path: String,
    pub is_dir: bool,
    pub bcj_x86: bool,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct ArchiveHeader {
    pub total_uncompressed_size: u64,
    pub entries: Vec<ArchiveEntry>,
    pub stream_offset: u64,
    pub stream_len: u64,
}

#[derive(Debug, Clone)]
pub enum PayloadSource<'a> {
    Bytes(&'a [u8]),
    FileSlice {
        path: PathBuf,
        offset: u64,
        len: u64,
    },
}

impl PayloadSource<'_> {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Bytes(b) => b.is_empty(),
            Self::FileSlice { len, .. } => *len == 0,
        }
    }

    pub fn byte_len(&self) -> u64 {
        match self {
            Self::Bytes(b) => b.len() as u64,
            Self::FileSlice { len, .. } => *len,
        }
    }

    fn open_stream_at(&self, rel_offset: u64, take_len: u64) -> Result<Box<dyn Read + '_>> {
        match self {
            Self::Bytes(b) => {
                let start = usize::try_from(rel_offset).context("归档偏移越界")?;
                let end = start
                    .checked_add(usize::try_from(take_len).context("归档长度越界")?)
                    .context("归档范围溢出")?;
                let slice = b.get(start..end).context("安装包数据被截断")?;
                Ok(Box::new(Cursor::new(slice)))
            }
            Self::FileSlice { path, offset, len } => {
                let end_rel = rel_offset.checked_add(take_len).context("归档范围溢出")?;
                if end_rel > *len {
                    bail!("安装包数据被截断");
                }
                let mut file = File::open(path).context("打开安装包文件失败")?;
                file.seek(SeekFrom::Start(offset.saturating_add(rel_offset)))?;
                Ok(Box::new(BufReader::with_capacity(
                    IO_BUF_SIZE,
                    file.take(take_len),
                )))
            }
        }
    }
}

/// 从 `GlesCodeSetup.exe` 自身尾部读取 `GLESOVL1` PE Overlay 负载定位信息，零拷贝映射而不加载整包进内存。
pub fn open_embedded_overlay(exe_path: &Path) -> Result<Option<PayloadSource<'static>>> {
    let mut file = File::open(exe_path).context("无法打开安装程序自身文件")?;
    let file_len = file.metadata()?.len();
    if file_len < OVERLAY_TRAILER_LEN + 20 {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(file_len - OVERLAY_TRAILER_LEN))?;
    let mut trailer = [0u8; 24];
    file.read_exact(&mut trailer)?;
    if &trailer[16..24] != OVERLAY_MAGIC {
        return Ok(None);
    }
    let payload_offset = u64::from_le_bytes(trailer[0..8].try_into().unwrap());
    let payload_len = u64::from_le_bytes(trailer[8..16].try_into().unwrap());
    if payload_len < 20
        || payload_offset
            .checked_add(payload_len)
            .and_then(|v| v.checked_add(OVERLAY_TRAILER_LEN))
            != Some(file_len)
    {
        bail!("安装包附加负载尾部校验失败，文件可能已损坏");
    }
    file.seek(SeekFrom::Start(payload_offset))?;
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic)?;
    if &magic != ARCHIVE_MAGIC {
        bail!("安装包负载格式无效");
    }
    Ok(Some(PayloadSource::FileSlice {
        path: exe_path.to_path_buf(),
        offset: payload_offset,
        len: payload_len,
    }))
}

fn read_u8<R: Read>(r: &mut R) -> Result<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    Ok(b[0])
}

fn read_u16<R: Read>(r: &mut R) -> Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_le_bytes(b))
}

fn read_u32<R: Read>(r: &mut R) -> Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_u64<R: Read>(r: &mut R) -> Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

/// 仅读取未压缩的文件清单头（约数百字节），无需解压即可完成空间估算与路径安全校验。
pub fn read_archive_header(source: &PayloadSource<'_>) -> Result<ArchiveHeader> {
    let total_len = source.byte_len();
    if total_len < 24 {
        bail!("安装包负载数据不完整");
    }
    let header_cap = total_len.min(16 * 1024 * 1024);
    let mut reader = source.open_stream_at(0, header_cap)?;
    let mut pos = 0u64;

    let mut magic = [0u8; 4];
    reader.read_exact(&mut magic)?;
    pos += 4;
    if &magic != ARCHIVE_MAGIC {
        bail!("安装包格式无效（缺少 GLPK 标识）");
    }
    let version = read_u32(&mut reader)?;
    pos += 4;
    if version != ARCHIVE_VERSION {
        bail!("不支持的安装包版本：{version}");
    }
    let total_uncompressed_size = read_u64(&mut reader)?;
    pos += 8;
    let entry_count = read_u32(&mut reader)?;
    pos += 4;
    if entry_count == 0 || entry_count > 100_000 {
        bail!("安装包文件清单数量异常：{entry_count}");
    }

    let mut entries = Vec::with_capacity(entry_count as usize);
    let mut sum_size = 0u64;
    for _ in 0..entry_count {
        let path_len = read_u16(&mut reader)? as usize;
        pos += 2;
        if path_len == 0 || path_len > 4096 {
            bail!("安装包条目路径长度异常");
        }
        let mut path_bytes = vec![0u8; path_len];
        reader.read_exact(&mut path_bytes)?;
        pos += path_len as u64;
        let path = String::from_utf8(path_bytes).context("安装包条目路径不是有效 UTF-8")?;
        safe_zip_rel(&path)?;

        let flags = read_u8(&mut reader)?;
        pos += 1;
        let size = read_u64(&mut reader)?;
        pos += 8;

        let is_dir = (flags & FLAG_IS_DIR) != 0;
        let bcj_x86 = (flags & FLAG_BCJ_X86) != 0;
        if !is_dir {
            sum_size = sum_size
                .checked_add(size)
                .context("安装包解压后总大小溢出")?;
        }
        entries.push(ArchiveEntry {
            path,
            is_dir,
            bcj_x86,
            size,
        });
    }

    if sum_size != total_uncompressed_size {
        bail!("安装包元数据大小校验不一致");
    }

    let stream_len = read_u64(&mut reader)?;
    pos += 8;
    if pos.checked_add(stream_len) != Some(total_len) {
        bail!("安装包压缩流长度校验失败");
    }

    Ok(ArchiveHeader {
        total_uncompressed_size,
        entries,
        stream_offset: pos,
        stream_len,
    })
}

pub fn payload_uncompressed_size_from_source(source: &PayloadSource<'_>) -> Result<u64> {
    Ok(read_archive_header(source)?.total_uncompressed_size)
}

pub fn zip_uncompressed_size(data: &[u8]) -> Result<u64> {
    payload_uncompressed_size_from_source(&PayloadSource::Bytes(data))
}

#[derive(Debug, Clone, Copy)]
pub struct PackStats {
    pub file_count: usize,
    pub raw_bytes: u64,
    pub archive_bytes: u64,
}

fn should_use_bcj(rel_path: &str, size: u64) -> bool {
    if size < 4096 {
        return false;
    }
    let lower = rel_path.to_ascii_lowercase();
    lower.ends_with(".exe") || lower.ends_with(".dll")
}

/// 将内存文件集合打包为 `GLPK` 固实归档（Zstd + 可选 x86-64 BCJ + XXH64 帧校验）。
pub fn pack_entries_to_vec(files: &[(&str, &[u8])], level: i32) -> Result<Vec<u8>> {
    let mut entries = Vec::with_capacity(files.len());
    let mut total_size = 0u64;
    for (name, data) in files {
        let rel = safe_zip_rel(name)?;
        let norm = rel.to_string_lossy().replace('\\', "/");
        let size = data.len() as u64;
        total_size = total_size.checked_add(size).context("总大小溢出")?;
        entries.push((
            ArchiveEntry {
                path: norm.clone(),
                is_dir: false,
                bcj_x86: should_use_bcj(&norm, size),
                size,
            },
            *data,
        ));
    }

    let mut compressed = Vec::new();
    {
        let mut encoder = create_zstd_encoder(&mut compressed, level, false)?;
        let mut bcj_out = Vec::new();
        for (entry, data) in &entries {
            if entry.bcj_x86 {
                let mut filter = BcjX86Filter::encoder();
                bcj_out.clear();
                filter.process(data, &mut bcj_out);
                filter.finish(&mut bcj_out);
                encoder.write_all(&bcj_out)?;
            } else {
                encoder.write_all(data)?;
            }
        }
        encoder.finish()?;
    }

    let mut out = Vec::with_capacity(256 + compressed.len());
    let meta: Vec<ArchiveEntry> = entries.into_iter().map(|(e, _)| e).collect();
    write_header(&mut out, total_size, &meta, compressed.len() as u64)?;
    out.extend_from_slice(&compressed);
    Ok(out)
}

/// 扫描暂存目录并生成 `GLPK` 固实归档，写入目标文件（供 `gles-pack` 构建工具调用）。
pub fn pack_directory_to_file(
    stage_dir: &Path,
    out_file: &mut File,
    level: i32,
    multithreaded: bool,
) -> Result<PackStats> {
    let mut raw_entries: Vec<(ArchiveEntry, PathBuf)> = Vec::new();
    collect_stage_files(stage_dir, stage_dir, &mut raw_entries)?;
    // 先放 PE 二进制（相近指令与符号相邻便于 Zstd LDM 跨文件去重），再放文本文件。
    raw_entries.sort_by(|a, b| {
        b.0.bcj_x86
            .cmp(&a.0.bcj_x86)
            .then_with(|| a.0.path.cmp(&b.0.path))
    });

    let total_size: u64 = raw_entries.iter().map(|(e, _)| e.size).sum();
    let entries: Vec<ArchiveEntry> = raw_entries.iter().map(|(e, _)| e.clone()).collect();

    let start_pos = out_file.stream_position()?;
    write_header(out_file, total_size, &entries, 0)?;
    let stream_len_pos = out_file.stream_position()? - 8;
    let stream_start = out_file.stream_position()?;

    {
        let writer = BufWriter::with_capacity(IO_BUF_SIZE, &mut *out_file);
        let mut encoder = create_zstd_encoder(writer, level, multithreaded)?;
        let mut buf = vec![0u8; CHUNK_SIZE];
        let mut bcj_out = Vec::with_capacity(CHUNK_SIZE + 8);

        for (entry, disk_path) in &raw_entries {
            if entry.is_dir {
                continue;
            }
            let mut f = File::open(disk_path)
                .with_context(|| format!("读取待打包文件失败: {}", disk_path.display()))?;
            if entry.bcj_x86 {
                let mut filter = BcjX86Filter::encoder();
                loop {
                    let n = f.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    bcj_out.clear();
                    filter.process(&buf[..n], &mut bcj_out);
                    encoder.write_all(&bcj_out)?;
                }
                bcj_out.clear();
                filter.finish(&mut bcj_out);
                encoder.write_all(&bcj_out)?;
            } else {
                loop {
                    let n = f.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    encoder.write_all(&buf[..n])?;
                }
            }
        }
        let mut bw = encoder.finish()?;
        bw.flush()?;
    }

    let end_pos = out_file.stream_position()?;
    let stream_len = end_pos - stream_start;
    out_file.seek(SeekFrom::Start(stream_len_pos))?;
    out_file.write_all(&stream_len.to_le_bytes())?;
    out_file.seek(SeekFrom::Start(end_pos))?;

    Ok(PackStats {
        file_count: raw_entries.len(),
        raw_bytes: total_size,
        archive_bytes: end_pos - start_pos,
    })
}

/// 将 `GLESOVL1` 24 字节定位尾追加到输出文件末尾。
pub fn write_overlay_trailer(out_file: &mut File, payload_offset: u64, payload_len: u64) -> Result<()> {
    out_file.write_all(&payload_offset.to_le_bytes())?;
    out_file.write_all(&payload_len.to_le_bytes())?;
    out_file.write_all(OVERLAY_MAGIC)?;
    out_file.flush()?;
    Ok(())
}

fn create_zstd_encoder<W: Write>(
    writer: W,
    level: i32,
    multithreaded: bool,
) -> Result<zstd::stream::write::Encoder<'static, W>> {
    let mut enc = zstd::stream::write::Encoder::new(writer, level)?;
    enc.include_checksum(true)?;
    if level >= 15 {
        let _ = enc.long_distance_matching(true);
        let _ = enc.window_log(26); // 64 MB 滑动窗口，覆盖整个 GlesCode.exe 并保持解压低内存占用
    }
    #[cfg(feature = "pack-mt")]
    if multithreaded {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().min(16) as u32)
            .unwrap_or(4);
        let _ = enc.multithread(threads);
    }
    #[cfg(not(feature = "pack-mt"))]
    let _ = multithreaded;
    Ok(enc)
}

fn write_header<W: Write>(
    w: &mut W,
    total_size: u64,
    entries: &[ArchiveEntry],
    stream_len: u64,
) -> Result<()> {
    w.write_all(ARCHIVE_MAGIC)?;
    w.write_all(&ARCHIVE_VERSION.to_le_bytes())?;
    w.write_all(&total_size.to_le_bytes())?;
    w.write_all(&(entries.len() as u32).to_le_bytes())?;
    for entry in entries {
        let bytes = entry.path.as_bytes();
        let path_len = u16::try_from(bytes.len()).context("条目路径过长")?;
        w.write_all(&path_len.to_le_bytes())?;
        w.write_all(bytes)?;
        let mut flags = 0u8;
        if entry.bcj_x86 {
            flags |= FLAG_BCJ_X86;
        }
        if entry.is_dir {
            flags |= FLAG_IS_DIR;
        }
        w.write_all(&[flags])?;
        w.write_all(&entry.size.to_le_bytes())?;
    }
    w.write_all(&stream_len.to_le_bytes())?;
    Ok(())
}

fn collect_stage_files(
    root: &Path,
    cur: &Path,
    out: &mut Vec<(ArchiveEntry, PathBuf)>,
) -> Result<()> {
    for entry in fs::read_dir(cur)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            bail!("打包目录包含不支持的符号链接：{}", path.display());
        }
        if meta.is_dir() {
            collect_stage_files(root, &path, out)?;
        } else if meta.is_file() {
            let rel = path.strip_prefix(root)?;
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            safe_zip_rel(&rel_str)?;
            let size = meta.len();
            out.push((
                ArchiveEntry {
                    path: rel_str.clone(),
                    is_dir: false,
                    bcj_x86: should_use_bcj(&rel_str, size),
                    size,
                },
                path,
            ));
        }
    }
    Ok(())
}

struct FileBackup {
    target: PathBuf,
    saved: PathBuf,
}

#[derive(Default)]
pub struct PayloadChanges {
    created: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
    backup_dir: Option<PathBuf>,
    backups: Vec<FileBackup>,
}

impl PayloadChanges {
    pub fn mkdir(&mut self, dir: &Path) -> Result<()> {
        match fs::metadata(dir) {
            Ok(meta) => {
                if !meta.is_dir() {
                    bail!("目标不是目录：{}", dir.display());
                }
                return Ok(());
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        if let Some(parent) = dir.parent()
            && parent != dir
            && !parent.as_os_str().is_empty()
        {
            self.mkdir(parent)?;
        }
        fs::create_dir(dir)?;
        self.dirs.push(dir.to_path_buf());
        Ok(())
    }

    pub fn backup(&mut self, root: &Path, target: &Path) -> Result<()> {
        if self.backup_dir.is_none() {
            let dir = root.join(format!(".gles-backup-{}", uuid::Uuid::new_v4().simple()));
            fs::create_dir(&dir)?;
            self.backup_dir = Some(dir);
        }
        let saved = self
            .backup_dir
            .as_ref()
            .unwrap()
            .join(self.backups.len().to_string());
        fs::rename(target, &saved)?;
        self.backups.push(FileBackup {
            target: target.to_path_buf(),
            saved,
        });
        Ok(())
    }

    pub fn finish(&mut self, commit: bool) -> Result<()> {
        let mut errs = Vec::new();
        if !commit {
            for p in &self.created {
                if let Err(e) = fs::remove_file(p)
                    && e.kind() != io::ErrorKind::NotFound
                {
                    errs.push(format!("{}: {e}", p.display()));
                }
            }
        }
        for b in &self.backups {
            if commit {
                if let Err(e) = fs::remove_file(&b.saved)
                    && e.kind() != io::ErrorKind::NotFound
                {
                    errs.push(format!("{}: {e}", b.saved.display()));
                }
            } else if fs::symlink_metadata(&b.target).is_err() {
                if let Err(e) = fs::rename(&b.saved, &b.target) {
                    errs.push(format!("恢复 {} 失败: {e}", b.target.display()));
                }
            } else {
                errs.push(format!(
                    "无法恢复 {}，备份保留在 {}",
                    b.target.display(),
                    b.saved.display()
                ));
            }
        }
        if let Some(dir) = &self.backup_dir
            && let Err(e) = fs::remove_dir(dir)
            && e.kind() != io::ErrorKind::NotFound
        {
            errs.push(format!("{}: {e}", dir.display()));
        }
        if !commit {
            for dir in self.dirs.iter().rev() {
                let _ = fs::remove_dir(dir);
            }
        }
        if !errs.is_empty() {
            bail!("{}", errs.join("; "));
        }
        Ok(())
    }

    /// 单遍流式解压 `GLPK` 归档：1 MB 读写缓冲 + 预分配磁盘空间 + 流式 BCJ 原位还原 + Zstd XXH64 帧校验。
    pub fn extract_payload<F>(
        &mut self,
        cancel: Option<&AtomicBool>,
        header: &ArchiveHeader,
        source: &PayloadSource<'_>,
        dest: &Path,
        mut on_progress: F,
    ) -> Result<Vec<String>>
    where
        F: FnMut(u64, u64, &str),
    {
        let total = header.total_uncompressed_size;
        let compressed_reader = source.open_stream_at(header.stream_offset, header.stream_len)?;
        let mut decoder = zstd::stream::read::Decoder::new(compressed_reader)
            .context("初始化 Zstd 解压器失败")?;

        let mut written = Vec::with_capacity(header.entries.len());
        let mut done = 0u64;
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let mut buf = vec![0u8; CHUNK_SIZE];
        let mut bcj_out = Vec::with_capacity(CHUNK_SIZE + 8);

        for entry in &header.entries {
            if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                bail!("安装已取消");
            }
            let rel = safe_zip_rel(&entry.path)?;
            let target = dest.join(&rel);
            if entry.is_dir {
                self.mkdir(&target)?;
                continue;
            }
            if let Some(parent) = target.parent() {
                self.mkdir(parent)?;
            }

            let file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)?;
            self.created.push(target.clone());
            // 预分配文件大小，减少 NTFS 碎片并显著加快连续大文件写入
            if entry.size > 0 {
                let _ = file.set_len(entry.size);
            }
            let mut out = BufWriter::with_capacity(IO_BUF_SIZE, file);
            let rel_slash = rel.to_string_lossy().replace('\\', "/");

            let mut remaining = entry.size;
            let mut bcj = entry.bcj_x86.then(BcjX86Filter::decoder);

            while remaining > 0 {
                if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                    bail!("安装已取消");
                }
                let want = (remaining as usize).min(buf.len());
                let n = decoder.read(&mut buf[..want])?;
                if n == 0 {
                    bail!("安装包压缩流意外结束，文件可能已损坏");
                }
                if let Some(filter) = bcj.as_mut() {
                    bcj_out.clear();
                    filter.process(&buf[..n], &mut bcj_out);
                    out.write_all(&bcj_out)?;
                } else {
                    out.write_all(&buf[..n])?;
                }
                remaining -= n as u64;
                done = done.saturating_add(n as u64);

                if last_emit.elapsed() >= Duration::from_millis(40) {
                    last_emit = Instant::now();
                    on_progress(done, total, &rel_slash);
                }
            }

            if let Some(mut filter) = bcj {
                bcj_out.clear();
                filter.finish(&mut bcj_out);
                out.write_all(&bcj_out)?;
            }
            out.flush()?;
            written.push(rel_slash);
        }

        // 读取至 Zstd 帧尾以触发 libzstd 自动验证 64 位 XXH64 内容校验和，同时防止尾部多余垃圾数据。
        let mut eof_probe = [0u8; 1];
        if decoder.read(&mut eof_probe)? != 0 {
            bail!("安装包解压流存在多余尾部数据，文件可能已损坏");
        }

        on_progress(total, total, "完成");
        Ok(written)
    }
}
