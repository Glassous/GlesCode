use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::core::PCWSTR;

use crate::ownership::{
    check_no_reparse, owned_file_path, remove_owned_file, same_install_dir,
    validate_payload_ownership,
};
use crate::payload::{
    PayloadChanges, PayloadSource, payload_uncompressed_size_from_source, read_archive_header,
};
use crate::process::{close_running_processes, path_inside, running_pids};
use crate::types::{CODE_EXTENSIONS, Manifest, Options, Progress, System, UninstallOptions};

pub fn validate_install_dir(sys: &System, dir: &str) -> Result<()> {
    let dir = dir.trim();
    if dir.is_empty() {
        bail!("请选择安装位置");
    }
    if dir.contains(['\0', '\r', '\n']) {
        bail!("安装路径包含无效字符");
    }
    let path = PathBuf::from(dir);
    if !path.is_absolute() {
        bail!("请输入完整的绝对安装路径");
    }
    if path.parent().is_none() {
        bail!("不能直接安装到磁盘根目录，请选择其子文件夹");
    }
    let win_dir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    if path_inside(Path::new(&win_dir), &path) {
        bail!("不建议将用户级安装放入 Windows 系统目录，请选择其它目录");
    }
    if !sys.local_app_data.as_os_str().is_empty()
        && (path_inside(&sys.user_data_dir(), &path) || path_inside(&path, &sys.user_data_dir()))
    {
        bail!("安装目录不能与 GlesCode 个人数据目录重叠");
    }
    check_no_reparse(&path)?;

    let probe_dir = match fs::symlink_metadata(&path) {
        Ok(meta) => {
            if !meta.is_dir() {
                bail!("目标路径不是目录：{}", path.display());
            }
            let has_entries = fs::read_dir(&path)?.next().is_some();
            if has_entries {
                let m = sys.load_manifest().ok();
                let allowed = m.as_ref().is_some_and(|manifest| {
                    same_install_dir(Path::new(&manifest.install_dir), &path)
                        && !manifest.files.is_empty()
                });
                if !allowed {
                    bail!("请选择空目录，或现有 GlesCode 的安装目录");
                }
            }
            path.clone()
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let mut ancestor = path.parent().map(Path::to_path_buf);
            loop {
                let Some(cur) = ancestor else {
                    bail!("目标磁盘或上级目录不存在：{}", path.display());
                };
                match fs::symlink_metadata(&cur) {
                    Ok(meta) => {
                        if !meta.is_dir() {
                            bail!("上级路径不是目录：{}", cur.display());
                        }
                        break cur;
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {
                        ancestor = cur.parent().map(Path::to_path_buf);
                    }
                    Err(err) => bail!("无法访问上级目录：{err}"),
                }
            }
        }
        Err(e) => bail!("无法访问该目录：{e}"),
    };

    let probe = probe_dir.join(format!(".gles-write-{}", uuid::Uuid::new_v4().simple()));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .with_context(|| format!("该目录没有写入权限：{}", probe_dir.display()))?;
    let _ = fs::remove_file(&probe);
    Ok(())
}

pub fn disk_free_bytes(dir: &Path) -> Result<u64> {
    let mut cur = dir;
    while !cur.exists() {
        if let Some(parent) = cur.parent() {
            cur = parent;
        } else {
            break;
        }
    }
    let s = cur.to_string_lossy();
    let root = if s.len() >= 2 && s.as_bytes()[1] == b':' {
        format!(r"{}\", &s[..2])
    } else {
        s.into_owned()
    };
    let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    let mut free = 0u64;
    unsafe {
        GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None)?;
    }
    Ok(free)
}

pub fn payload_uncompressed_size(data: &[u8]) -> Result<u64> {
    payload_uncompressed_size_from_source(&PayloadSource::Bytes(data))
}

pub fn has_running_processes(dir: &Path) -> bool {
    if !dir.exists() {
        return false;
    }
    running_pids(dir).map(|v| !v.is_empty()).unwrap_or(false)
}

pub fn install<F>(
    sys: &System,
    opts: Options,
    version: &str,
    payload: &[u8],
    close_running: bool,
    cancel: Option<&AtomicBool>,
    on_progress: F,
) -> Result<Manifest>
where
    F: FnMut(Progress),
{
    install_from_source(
        sys,
        opts,
        version,
        &PayloadSource::Bytes(payload),
        close_running,
        cancel,
        on_progress,
    )
}

pub fn install_from_source<F>(
    sys: &System,
    mut opts: Options,
    version: &str,
    payload: &PayloadSource<'_>,
    close_running: bool,
    cancel: Option<&AtomicBool>,
    mut on_progress: F,
) -> Result<Manifest>
where
    F: FnMut(Progress),
{
    if payload.is_empty() {
        bail!("安装包未嵌入负载文件，请重新构建安装程序");
    }
    on_progress(Progress {
        percent: 0,
        step: "准备安装".into(),
        detail: "正在校验安装目录".into(),
    });
    validate_install_dir(sys, &opts.dir)?;
    let abs_dir = PathBuf::from(opts.dir.trim());
    opts.dir = abs_dir.to_string_lossy().to_string();

    let header = read_archive_header(payload).context("安装包损坏或格式无效")?;
    let total_bytes = header.total_uncompressed_size;
    if let Ok(free) = disk_free_bytes(&abs_dir) {
        let needed = total_bytes.saturating_add(64 << 20);
        if free < needed {
            bail!(
                "磁盘剩余空间不足，至少需要 {} MB 可用空间",
                needed / (1024 * 1024)
            );
        }
    }

    let old_manifest = sys.load_manifest().ok();
    let replacements = validate_payload_ownership(&header, &abs_dir, old_manifest.as_ref())?;
    if close_running && abs_dir.exists() {
        on_progress(Progress {
            percent: 1,
            step: "准备安装".into(),
            detail: "正在检查运行中的 GlesCode".into(),
        });
        let _ = close_running_processes(&abs_dir);
    }

    on_progress(Progress {
        percent: 2,
        step: "解压文件".into(),
        detail: "正在释放程序文件".into(),
    });
    let mut changes = PayloadChanges::default();
    let install_result = (|| -> Result<Manifest> {
        changes.mkdir(&abs_dir)?;
        for target in &replacements {
            if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                bail!("安装已取消");
            }
            changes.backup(&abs_dir, target)?;
        }
        let mut written =
            changes.extract_payload(cancel, &header, payload, &abs_dir, |done, total, cur| {
                let pct = 2
                    + (done
                        .saturating_mul(86)
                        .checked_div(total)
                        .unwrap_or(0)
                        .min(86) as u8);
                on_progress(Progress {
                    percent: pct,
                    step: "解压文件".into(),
                    detail: cur.to_string(),
                });
            })?;
        written.sort();

        let extensions = if opts.file_assoc {
            CODE_EXTENSIONS.iter().map(|s| (*s).to_string()).collect()
        } else {
            Vec::new()
        };
        let manifest = Manifest {
            version: version.to_string(),
            install_dir: opts.dir.clone(),
            options: opts.clone(),
            files: written.clone(),
            extensions_added: extensions,
        };
        sys.save_manifest(&manifest)
            .context("保存安装清单失败")?;

        on_progress(Progress {
            percent: 90,
            step: "系统集成".into(),
            detail: "正在写入环境变量、右键菜单与快捷方式".into(),
        });
        let added = sys.apply_registry(&opts, &abs_dir, version, (total_bytes / 1024) as u32)?;
        let moved_dir = old_manifest.as_ref().is_some_and(|m| {
            !m.install_dir.is_empty() && !same_install_dir(Path::new(&m.install_dir), &abs_dir)
        });
        let path_step = (|| -> Result<()> {
            if opts.add_to_path {
                sys.update_user_path(&opts.dir, false)?;
            } else {
                sys.update_user_path(&opts.dir, true)?;
            }
            if moved_dir && let Some(old) = &old_manifest {
                sys.update_user_path(&old.install_dir, true)?;
            }
            sys.apply_shortcuts(&opts, &abs_dir)?;
            Ok(())
        })();
        if let Err(err) = path_step {
            let _ = sys.remove_registry(&added);
            if let Some(old) = &old_manifest {
                let _ = sys.save_manifest(old);
            } else {
                let _ = fs::remove_file(sys.manifest_path());
            }
            bail!("写入系统集成信息失败：{err}");
        }

        // 覆盖安装时清理旧清单中本次已移除的文件。
        let new_set: HashSet<String> = written
            .iter()
            .map(|r| r.replace('/', "\\").to_ascii_lowercase())
            .collect();
        if let Some(old) = &old_manifest
            && same_install_dir(Path::new(&old.install_dir), &abs_dir)
        {
            for rel in &old.files {
                let key = rel.replace('/', "\\").to_ascii_lowercase();
                if !new_set.contains(&key) {
                    let _ = remove_owned_file(&abs_dir, rel);
                }
            }
        }
        Ok(manifest)
    })();

    match install_result {
        Ok(manifest) => {
            changes.finish(true)?;
            on_progress(Progress {
                percent: 100,
                step: "安装完成".into(),
                detail: "GlesCode 已准备就绪".into(),
            });
            Ok(manifest)
        }
        Err(err) => {
            let _ = changes.finish(false);
            Err(err)
        }
    }
}

pub fn uninstall<F>(
    sys: &System,
    fallback_dir: Option<&Path>,
    uopts: UninstallOptions,
    mut on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(Progress),
{
    let m = sys
        .load_manifest()
        .map_err(|_| anyhow::anyhow!("未找到有效安装清单，无法安全卸载；请先备份文件并恢复安装清单"))?;
    if m.install_dir.is_empty() || m.files.is_empty() {
        bail!("未找到有效安装清单，无法安全卸载；请先备份文件并恢复安装清单");
    }
    let dir = PathBuf::from(&m.install_dir);
    if !dir.is_absolute()
        || dir.parent().is_none()
        || fallback_dir.is_some_and(|fb| !same_install_dir(&dir, fb))
    {
        bail!("卸载器所在目录与安装清单不匹配");
    }
    check_no_reparse(&dir)?;
    if !sys.local_app_data.as_os_str().is_empty()
        && (path_inside(&sys.user_data_dir(), &dir) || path_inside(&dir, &sys.user_data_dir()))
    {
        bail!("安装目录与个人数据目录重叠，无法安全卸载");
    }

    let mut has_uninstaller = false;
    for rel in &m.files {
        owned_file_path(&dir, rel)?;
        if rel.replace('/', "\\").eq_ignore_ascii_case("Uninstall.exe") {
            has_uninstaller = true;
        }
    }
    if !has_uninstaller {
        bail!("安装清单未登记卸载器，无法安全卸载");
    }
    if uopts.delete_user_data {
        if sys.local_app_data.as_os_str().is_empty() || !sys.user_data_dir().is_absolute() {
            bail!("无法确认个人数据目录");
        }
        check_no_reparse(&sys.user_data_dir())?;
    }

    on_progress(Progress {
        percent: 5,
        step: "关闭进程".into(),
        detail: "正在关闭正在运行的 GlesCode".into(),
    });
    let _ = close_running_processes(&dir);

    on_progress(Progress {
        percent: 18,
        step: "移除快捷方式".into(),
        detail: "正在清理桌面与开始菜单快捷方式".into(),
    });
    sys.remove_shortcuts();

    on_progress(Progress {
        percent: 32,
        step: "清理注册表".into(),
        detail: "正在移除右键菜单、文件关联与卸载项".into(),
    });
    let _ = sys.remove_registry(&m.extensions_added);
    let _ = sys.update_user_path(&m.install_dir, true);

    on_progress(Progress {
        percent: 52,
        step: "删除程序文件".into(),
        detail: "正在清理程序文件".into(),
    });
    for rel in &m.files {
        if rel.replace('/', "\\").eq_ignore_ascii_case("Uninstall.exe") {
            continue;
        }
        remove_owned_file(&dir, rel).context("清理程序文件失败")?;
    }

    on_progress(Progress {
        percent: 78,
        step: "清理安装记录".into(),
        detail: "正在移除安装清单".into(),
    });
    let _ = fs::remove_file(sys.manifest_path());

    if uopts.delete_user_data {
        on_progress(Progress {
            percent: 88,
            step: "删除个人数据".into(),
            detail: "正在删除扩展、配置与缓存数据".into(),
        });
        let _ = fs::remove_dir_all(sys.user_data_dir());
    }

    on_progress(Progress {
        percent: 100,
        step: "卸载完成".into(),
        detail: "GlesCode 已从计算机移除".into(),
    });
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, Write};
    use tempfile::tempdir;
    use windows_registry::CURRENT_USER;

    struct TestEnv {
        sys: System,
        _tmp: tempfile::TempDir,
        reg_leaf: String,
    }

    impl TestEnv {
        fn new() -> Self {
            let tmp = tempdir().unwrap();
            let leaf = format!("t_{}", uuid::Uuid::new_v4().simple());
            let base = format!(r"Software\GlesCodeRustTests\{leaf}");
            let _ = CURRENT_USER.create(&base).unwrap();
            Self {
                sys: System {
                    reg_base: base,
                    local_app_data: tmp.path().join("Local"),
                    app_data: tmp.path().join("Roaming"),
                    desktop_dir: Some(tmp.path().join("Desktop")),
                    skip_broadcast: true,
                },
                _tmp: tmp,
                reg_leaf: leaf,
            }
        }
    }

    impl Drop for TestEnv {
        fn drop(&mut self) {
            let _ = CURRENT_USER
                .remove_tree(format!(r"Software\GlesCodeRustTests\{}", self.reg_leaf));
        }
    }

    fn make_payload(files: &[(&str, &[u8])]) -> Vec<u8> {
        crate::payload::pack_entries_to_vec(files, 3).unwrap()
    }

    #[test]
    fn validates_dirs_without_side_effects_and_rejects_bad_paths() {
        let env = TestEnv::new();
        assert!(validate_install_dir(&env.sys, r"C:\").is_err());
        assert!(validate_install_dir(&env.sys, r"relative\dir").is_err());
        let nested = env._tmp.path().join("nested").join("new").join("GlesCode");
        validate_install_dir(&env.sys, nested.to_str().unwrap()).unwrap();
        assert!(!env._tmp.path().join("nested").exists());
    }

    #[test]
    fn rejects_zip_slip_and_windows_aliases() {
        for bad in ["../evil.txt", "a/../b", "a/file.txt.", "a/file.txt ", "."] {
            assert!(crate::payload::safe_zip_rel(bad).is_err(), "{bad} should fail");
        }
    }

    #[test]
    fn end_to_end_install_upgrade_path_toggle_and_safe_uninstall() {
        let env = TestEnv::new();
        let dir = env._tmp.path().join("Programs").join("GlesCode");
        // 含 >4KB 伪 PE 内容以验证 BCJ 编解码与 Zstd XXH64 帧校验端到端一致
        let mut fake_exe = vec![0x90u8; 8192];
        fake_exe[100..105].copy_from_slice(&[0xE8, 0x10, 0x02, 0x00, 0x00]);
        fake_exe[4096..4101].copy_from_slice(&[0xE9, 0xF0, 0xFE, 0xFF, 0xFF]);

        let payload = make_payload(&[
            ("GlesCode.exe", &fake_exe),
            ("Uninstall.exe", b"uninst-v1"),
            ("LICENSE", b"MIT"),
            ("notices/GPUI.txt", b"Apache-2.0"),
        ]);

        let opts = Options::defaults_for(dir.to_string_lossy().to_string());
        let m = install(&env.sys, opts.clone(), "0.2.0", &payload, false, None, |_| {}).unwrap();
        assert_eq!(m.version, "0.2.0");
        assert_eq!(fs::read(dir.join("GlesCode.exe")).unwrap(), fake_exe);
        assert!(env.sys.start_menu_dir().join("GlesCode.lnk").is_file());
        assert!(env.sys.start_menu_dir().join("卸载 GlesCode.lnk").is_file());

        // 用户新建无关文件，升级与卸载都必须保留。
        let user_note = dir.join("user-note.txt");
        fs::write(&user_note, "keep-me").unwrap();
        let user_settings = env.sys.user_data_dir().join("settings.json");
        fs::write(&user_settings, "{}").unwrap();

        // 同目录升级并取消 AddToPath，应自动清理旧 PATH。
        let mut opts2 = opts;
        opts2.add_to_path = false;
        install(&env.sys, opts2, "0.2.1", &payload, false, None, |_| {}).unwrap();
        let path_val = CURRENT_USER
            .open(env.sys.reg_path(crate::types::ENVIRONMENT_REL))
            .ok()
            .and_then(|k| k.get_string("Path").ok())
            .unwrap_or_default();
        assert!(!path_val
            .to_ascii_lowercase()
            .contains(&dir.to_string_lossy().to_ascii_lowercase()));

        // 安全卸载（不勾选删除个人数据）。
        uninstall(
            &env.sys,
            Some(&dir),
            UninstallOptions {
                delete_user_data: false,
            },
            |_| {},
        )
        .unwrap();
        assert!(!dir.join("GlesCode.exe").exists());
        assert_eq!(fs::read_to_string(&user_note).unwrap(), "keep-me");
        assert_eq!(fs::read_to_string(&user_settings).unwrap(), "{}");

        // 无清单再次卸载必须拒绝。
        assert!(uninstall(&env.sys, Some(&dir), UninstallOptions::default(), |_| {}).is_err());
    }

    #[test]
    fn reads_and_installs_from_pe_overlay_file_slice() {
        let env = TestEnv::new();
        let stage = env._tmp.path().join("stage");
        fs::create_dir_all(stage.join("notices")).unwrap();
        let mut fake_exe = vec![0xCCu8; 6000];
        fake_exe[256..261].copy_from_slice(&[0xE8, 0x34, 0x12, 0x00, 0x00]);
        fs::write(stage.join("GlesCode.exe"), &fake_exe).unwrap();
        fs::write(stage.join("Uninstall.exe"), b"uninst-bin").unwrap();
        fs::write(stage.join("notices/THIRD_PARTY.txt"), b"MIT").unwrap();

        let stub_path = env._tmp.path().join("FakeSetup.exe");
        let mut f = fs::File::create(&stub_path).unwrap();
        f.write_all(b"MZ-FAKE-PE-STUB-HEADER-1234567890").unwrap();
        let payload_offset = f.stream_position().unwrap();
        let stats = crate::payload::pack_directory_to_file(&stage, &mut f, 3, false).unwrap();
        crate::payload::write_overlay_trailer(&mut f, payload_offset, stats.archive_bytes).unwrap();
        drop(f);

        let src = crate::payload::open_embedded_overlay(&stub_path)
            .unwrap()
            .expect("overlay should be detected");
        assert_eq!(
            crate::payload::payload_uncompressed_size_from_source(&src).unwrap(),
            stats.raw_bytes
        );

        let dest = env._tmp.path().join("InstallTarget");
        let opts = Options::defaults_for(dest.to_string_lossy().to_string());
        install_from_source(&env.sys, opts, "0.2.0", &src, false, None, |_| {}).unwrap();
        assert_eq!(fs::read(dest.join("GlesCode.exe")).unwrap(), fake_exe);
        assert_eq!(fs::read(dest.join("Uninstall.exe")).unwrap(), b"uninst-bin");
    }

    #[test]
    fn benchmarks_and_verifies_built_release_setup_if_present() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap();
        let setup_exe = root.join("release").join("GlesCode-0.2.0-win-x64-setup.exe");
        let dist_gui = root.join("dist").join("GlesCode.exe");
        let dist_uninst = root.join("dist").join("Uninstall.exe");
        if !setup_exe.is_file() || !dist_gui.is_file() || !dist_uninst.is_file() {
            return;
        }

        let env = TestEnv::new();
        let dest = env._tmp.path().join("Programs").join("GlesCode");
        let opts = Options::defaults_for(dest.to_string_lossy().to_string());

        let t0 = std::time::Instant::now();
        let src = crate::payload::open_embedded_overlay(&setup_exe)
            .unwrap()
            .expect("release setup must contain GLESOVL1 overlay");
        let t_header = std::time::Instant::now();
        let _header = crate::payload::read_archive_header(&src).unwrap();
        let header_us = t_header.elapsed().as_micros();

        let t_install = std::time::Instant::now();
        let manifest =
            install_from_source(&env.sys, opts, "0.2.0", &src, false, None, |_| {}).unwrap();
        let install_ms = t_install.elapsed().as_millis();
        let total_ms = t0.elapsed().as_millis();

        assert_eq!(fs::read(dest.join("GlesCode.exe")).unwrap(), fs::read(&dist_gui).unwrap());
        assert_eq!(
            fs::read(dest.join("Uninstall.exe")).unwrap(),
            fs::read(&dist_uninst).unwrap()
        );
        assert!(env.sys.start_menu_dir().join("GlesCode.lnk").is_file());
        assert!(env.sys.start_menu_dir().join("卸载 GlesCode.lnk").is_file());
        assert!(env.sys.desktop_dir().unwrap().join("GlesCode.lnk").is_file());

        let t_uninst = std::time::Instant::now();
        uninstall(&env.sys, Some(&dest), UninstallOptions::default(), |_| {}).unwrap();
        let uninst_ms = t_uninst.elapsed().as_millis();
        assert!(!dest.join("GlesCode.exe").exists());

        println!(
            "REAL SETUP BENCHMARK: files={} header={}us install={}ms total={}ms uninstall={}ms",
            manifest.files.len(),
            header_us,
            install_ms,
            total_ms,
            uninst_ms
        );
    }
}
