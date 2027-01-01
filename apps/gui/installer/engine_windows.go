package installer

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"syscall"

	"golang.org/x/sys/windows"
)

// ValidateInstallDir 校验安装目录可写、非根目录且不位于系统目录内。
func ValidateInstallDir(dir string) error {
	return validateInstallDir(DefaultSystem(), dir)
}

func validateInstallDir(sys *System, dir string) error {
	dir = strings.TrimSpace(dir)
	if dir == "" {
		return errors.New("请选择安装位置")
	}
	if strings.ContainsAny(dir, "\x00\r\n") {
		return errors.New("安装路径包含无效字符")
	}
	if !filepath.IsAbs(dir) {
		return errors.New("请输入完整的绝对安装路径")
	}
	abs, err := filepath.Abs(dir)
	if err != nil {
		return errors.New("安装路径无效")
	}
	if parent := filepath.Dir(abs); parent == abs {
		return errors.New("不能直接安装到磁盘根目录，请选择其子文件夹")
	}
	if vol := filepath.VolumeName(abs); strings.EqualFold(strings.TrimRight(abs, `\/`), vol) {
		return errors.New("不能直接安装到磁盘根目录，请选择其子文件夹")
	}
	winDir := os.Getenv("SystemRoot")
	if winDir == "" {
		winDir = `C:\Windows`
	}
	if pathInside(winDir, abs) || strings.EqualFold(filepath.Clean(abs), filepath.Clean(winDir)) {
		return errors.New("不建议将用户级安装放入 Windows 系统目录，请选择其它目录")
	}
	// 仅允许空目录或当前安装清单确认的目录；拒绝共享目录和个人数据目录。
	if sys.LocalAppData != "" && (pathInside(sys.userDataDir(), abs) || pathInside(abs, sys.userDataDir())) {
		return errors.New("安装目录不能与 GlesCode 个人数据目录重叠")
	}
	if err := checkNoReparse(abs); err != nil {
		return err
	}
	probeDir := abs
	info, err := os.Lstat(abs)
	if err == nil {
		if !info.IsDir() {
			return fmt.Errorf("目标路径不是目录：%s", abs)
		}
		entries, err := os.ReadDir(abs)
		if err != nil {
			return err
		}
		if len(entries) != 0 {
			m, err := sys.loadManifest()
			if err != nil || !sameInstallDir(m.InstallDir, abs) || len(m.Files) == 0 {
				return errors.New("请选择空目录，或现有 GlesCode 的安装目录")
			}
		}
	} else if os.IsNotExist(err) {
		// 目录尚未创建时，向上查找最近已存在的祖先目录探测写权限，避免校验阶段残留空目录。
		ancestor := filepath.Dir(abs)
		for {
			ai, aerr := os.Lstat(ancestor)
			if aerr == nil {
				if !ai.IsDir() {
					return fmt.Errorf("上级路径不是目录：%s", ancestor)
				}
				probeDir = ancestor
				break
			}
			if !os.IsNotExist(aerr) {
				return fmt.Errorf("无法访问上级目录：%w", aerr)
			}
			parent := filepath.Dir(ancestor)
			if parent == ancestor {
				return fmt.Errorf("目标磁盘或上级目录不存在：%s", ancestor)
			}
			ancestor = parent
		}
	} else {
		return fmt.Errorf("无法访问该目录：%w", err)
	}
	probe, err := os.CreateTemp(probeDir, ".gles-write-*")
	if err != nil {
		return fmt.Errorf("该目录没有写入权限：%w", err)
	}
	probePath := probe.Name()
	probe.Close()
	_ = os.Remove(probePath)
	return nil
}

// DiskFreeBytes 返回安装目录所在卷可用字节数。
func DiskFreeBytes(dir string) (uint64, error) {
	if _, err := os.Stat(dir); err != nil {
		if parent := filepath.Dir(dir); parent != dir {
			return DiskFreeBytes(parent)
		}
	}
	return dirFreeBytes(dir)
}

// PayloadUncompressedSize 返回压缩包解压后的总字节数。
func PayloadUncompressedSize(data []byte) (int64, error) { return zipUncompressedSize(data) }

// HasRunningProcesses 判断目标目录下是否有正在运行的程序进程。
func HasRunningProcesses(dir string) bool {
	pids, err := RunningPIDs(dir)
	return err == nil && len(pids) > 0
}

func dirFreeBytes(dir string) (uint64, error) {
	root := filepath.VolumeName(dir) + `\`
	if root == `\` {
		root = dir
	}
	p, err := syscall.UTF16PtrFromString(root)
	if err != nil {
		return 0, err
	}
	var free uint64
	err = windows.GetDiskFreeSpaceEx(p, &free, nil, nil)
	return free, err
}

func emitStep(fn func(Progress), pct int, step, detail string) {
	if fn != nil {
		fn(Progress{Percent: pct, Step: step, Detail: detail})
	}
}

// Install 执行完整安装：关闭旧进程、解压负载、保存清单并写入系统集成信息。
func Install(ctx context.Context, sys *System, opts Options, version string, payload []byte, closeRunning bool, onProgress func(Progress)) (manifest *Manifest, installErr error) {
	if len(payload) == 0 {
		return nil, errors.New("安装包未嵌入负载文件，请重新构建安装程序")
	}
	emitStep(onProgress, 0, "准备安装", "正在校验安装目录")
	if err := validateInstallDir(sys, opts.Dir); err != nil {
		return nil, err
	}
	absDir, err := filepath.Abs(strings.TrimSpace(opts.Dir))
	if err != nil {
		return nil, err
	}
	opts.Dir = absDir

	if err := ctx.Err(); err != nil {
		return nil, err
	}

	totalBytes, err := zipUncompressedSize(payload)
	if err != nil {
		return nil, fmt.Errorf("安装包损坏或格式无效：%w", err)
	}
	if free, ferr := dirFreeBytes(absDir); ferr == nil && free < uint64(totalBytes)+64<<20 {
		return nil, fmt.Errorf("磁盘剩余空间不足，至少需要 %d MB 可用空间", (totalBytes+64<<20)/(1024*1024))
	}

	oldManifest, _ := sys.loadManifest()
	replacements, err := validatePayloadOwnership(payload, absDir, oldManifest)
	if err != nil {
		return nil, err
	}
	if closeRunning {
		emitStep(onProgress, 1, "准备安装", "正在检查运行中的 GlesCode")
		_ = CloseRunningProcesses(absDir)
	}

	emitStep(onProgress, 2, "解压文件", "正在释放程序文件")
	var lastPct = -1
	var changes payloadChanges
	committed := false
	defer func() {
		if committed {
			return
		}
		if err := changes.finish(false); err != nil {
			installErr = errors.Join(installErr, fmt.Errorf("清理或恢复安装文件失败：%w", err))
		}
	}()
	if err := changes.mkdir(absDir); err != nil {
		return nil, fmt.Errorf("无法创建安装目录：%w", err)
	}
	for _, target := range replacements {
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		if err := changes.backup(absDir, target); err != nil {
			return nil, err
		}
	}
	written, err := changes.extractZip(ctx, payload, absDir, func(done, total int64, current string) {
		pct := 2
		if total > 0 {
			pct = 2 + int(done*86/total)
		}
		if pct != lastPct {
			lastPct = pct
			emitStep(onProgress, pct, "解压文件", current)
		}
	})
	if err != nil {
		if errors.Is(err, context.Canceled) {
			return nil, errors.New("安装已取消")
		}
		return nil, fmt.Errorf("解压程序文件失败：%w", err)
	}

	// 清单写入失败时，系统集成尚未改变，文件由上面的延迟操作恢复。
	var extensions []string
	if opts.FileAssoc {
		extensions = CodeExtensions
	}
	sort.Strings(written)
	m := &Manifest{
		Version:         version,
		InstallDir:      absDir,
		Options:         opts,
		Files:           written,
		ExtensionsAdded: extensions,
	}
	if err := sys.saveManifest(m); err != nil {
		return nil, fmt.Errorf("保存安装清单失败：%w", err)
	}

	emitStep(onProgress, 90, "系统集成", "正在写入环境变量与右键菜单")
	added, err := sys.applyRegistry(opts, absDir, version, uint32(totalBytes/1024))
	pathAdded := false
	pathRemovedCur := false
	pathRemovedOld := false
	movedDir := oldManifest != nil && oldManifest.InstallDir != "" && !sameInstallDir(oldManifest.InstallDir, absDir)
	if err == nil {
		if opts.AddToPath {
			pathAdded, err = sys.updateUserPath(absDir, false)
		} else {
			pathRemovedCur, err = sys.updateUserPath(absDir, true)
		}
	}
	if err == nil && movedDir {
		pathRemovedOld, err = sys.updateUserPath(oldManifest.InstallDir, true)
	}
	if err == nil {
		err = sys.applyShortcuts(opts, absDir)
	}
	if err != nil {
		if pathAdded {
			_, pathErr := sys.updateUserPath(absDir, true)
			err = errors.Join(err, pathErr)
		}
		if pathRemovedCur {
			_, pathErr := sys.updateUserPath(absDir, false)
			err = errors.Join(err, pathErr)
		}
		if pathRemovedOld {
			_, pathErr := sys.updateUserPath(oldManifest.InstallDir, false)
			err = errors.Join(err, pathErr)
		}
		err = errors.Join(err, sys.removeRegistry(added))
		if oldManifest != nil {
			err = errors.Join(err, sys.saveManifest(oldManifest))
			_, regErr := sys.applyRegistry(oldManifest.Options, oldManifest.InstallDir, oldManifest.Version, 0)
			err = errors.Join(err, regErr, sys.applyShortcuts(oldManifest.Options, oldManifest.InstallDir))
		} else {
			err = errors.Join(err, os.Remove(sys.manifestPath()))
		}
		return nil, fmt.Errorf("写入系统集成信息失败：%w", err)
	}
	committed = true
	// 覆盖安装时删除旧包中本次已不存在的文件。
	newSet := map[string]bool{}
	for _, rel := range written {
		newSet[strings.ToLower(filepath.Clean(filepath.FromSlash(rel)))] = true
	}
	if oldManifest != nil && strings.EqualFold(oldManifest.InstallDir, absDir) {
		for _, rel := range oldManifest.Files {
			if !newSet[strings.ToLower(filepath.Clean(filepath.FromSlash(rel)))] {
				_ = removeOwnedFile(absDir, rel)
			}
		}
	}

	if err := changes.finish(true); err != nil {
		return m, fmt.Errorf("安装已完成，但清理旧文件备份失败：%w", err)
	}
	emitStep(onProgress, 100, "安装完成", "GlesCode 已准备就绪")
	return m, nil
}

// Uninstall 移除程序文件、注册表、PATH 与快捷方式；是否删除用户数据由 uopts 决定。
func Uninstall(ctx context.Context, sys *System, fallbackDir string, uopts UninstallOptions, onProgress func(Progress)) (string, error) {
	m, err := sys.loadManifest()
	if err != nil || m.InstallDir == "" || len(m.Files) == 0 {
		return "", errors.New("未找到有效安装清单，无法安全卸载；请先备份文件并恢复安装清单")
	}
	dir := filepath.Clean(m.InstallDir)
	if !filepath.IsAbs(dir) || filepath.Dir(dir) == dir || (fallbackDir != "" && !sameInstallDir(dir, fallbackDir)) {
		return "", errors.New("卸载器所在目录与安装清单不匹配")
	}
	if err := checkNoReparse(dir); err != nil {
		return "", err
	}
	if sys.LocalAppData != "" && (pathInside(sys.userDataDir(), dir) || pathInside(dir, sys.userDataDir())) {
		return "", errors.New("安装目录与个人数据目录重叠，无法安全卸载")
	}
	// 在修改系统集成信息前验证清单；只允许清单登记的普通文件。
	hasUninstaller := false
	for _, rel := range m.Files {
		if _, err := ownedFilePath(dir, rel); err != nil {
			return "", err
		}
		if strings.EqualFold(filepath.Clean(filepath.FromSlash(rel)), "Uninstall.exe") {
			hasUninstaller = true
		}
	}
	if !hasUninstaller {
		return "", errors.New("安装清单未登记卸载器，无法安全卸载")
	}
	if err := ctx.Err(); err != nil {
		return "", err
	}
	if uopts.DeleteUserData && (sys.LocalAppData == "" || !filepath.IsAbs(sys.userDataDir())) {
		return "", errors.New("无法确认个人数据目录")
	}
	if uopts.DeleteUserData {
		if err := checkNoReparse(sys.userDataDir()); err != nil {
			return "", err
		}
	}

	emitStep(onProgress, 5, "关闭进程", "正在关闭正在运行的 GlesCode")
	_ = CloseRunningProcesses(dir)

	emitStep(onProgress, 18, "移除快捷方式", "正在清理桌面与开始菜单快捷方式")
	sys.removeShortcuts()

	emitStep(onProgress, 32, "清理注册表", "正在移除右键菜单、文件关联与卸载项")
	_ = sys.removeRegistry(m.ExtensionsAdded)
	_, _ = sys.updateUserPath(dir, true)

	emitStep(onProgress, 52, "删除程序文件", "正在清理运行时与程序文件")
	for _, rel := range m.Files {
		if strings.EqualFold(filepath.Clean(filepath.FromSlash(rel)), "Uninstall.exe") {
			continue // 当前正在运行的卸载器留待自删脚本删除
		}
		if err := removeOwnedFile(dir, rel); err != nil {
			return "", fmt.Errorf("清理程序文件失败：%w", err)
		}
	}

	emitStep(onProgress, 78, "清理安装记录", "正在移除安装清单")
	_ = os.Remove(sys.manifestPath())

	if uopts.DeleteUserData {
		emitStep(onProgress, 88, "删除个人数据", "正在删除扩展、配置与缓存数据")
		_ = os.RemoveAll(sys.userDataDir())
	}
	emitStep(onProgress, 100, "卸载完成", "GlesCode 已从计算机移除")
	return dir, nil
}
