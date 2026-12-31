package installer

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"syscall"

	"golang.org/x/sys/windows"
)

// ValidateInstallDir 校验安装目录可写、非根目录且不位于系统目录内。
func ValidateInstallDir(dir string) error {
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
	if err := os.MkdirAll(abs, 0755); err != nil {
		return fmt.Errorf("无法创建该目录（可能没有写入权限）：%w", err)
	}
	probe, err := os.CreateTemp(abs, ".gles-write-*")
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

// Install 执行完整安装：关闭旧进程、解压负载、写注册表/快捷方式/PATH 并记录清单。
func Install(ctx context.Context, sys *System, opts Options, version string, payload []byte, closeRunning bool, onProgress func(Progress)) (*Manifest, error) {
	if len(payload) == 0 {
		return nil, errors.New("安装包未嵌入负载文件，请重新构建安装程序")
	}
	emitStep(onProgress, 0, "准备安装", "正在校验安装目录")
	if err := ValidateInstallDir(opts.Dir); err != nil {
		return nil, err
	}
	absDir, err := filepath.Abs(opts.Dir)
	if err != nil {
		return nil, err
	}
	opts.Dir = absDir

	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if closeRunning {
		emitStep(onProgress, 1, "准备安装", "正在检查运行中的 GlesCode")
		_ = CloseRunningProcesses(absDir)
	}

	totalBytes, err := zipUncompressedSize(payload)
	if err != nil {
		return nil, fmt.Errorf("安装包损坏或格式无效：%w", err)
	}
	if free, ferr := dirFreeBytes(absDir); ferr == nil && free < uint64(totalBytes)+64<<20 {
		return nil, fmt.Errorf("磁盘剩余空间不足，至少需要 %d MB 可用空间", (totalBytes+64<<20)/(1024*1024))
	}

	oldManifest, _ := sys.loadManifest()
	emitStep(onProgress, 2, "解压文件", "正在释放程序文件")
	var lastPct = -1
	written, created, _, err := extractZip(ctx, payload, absDir, func(done, total int64, current string) {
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
		rollbackCreated(created, absDir)
		if errors.Is(err, context.Canceled) {
			return nil, errors.New("安装已取消")
		}
		return nil, fmt.Errorf("解压程序文件失败：%w", err)
	}

	// 覆盖安装时删除旧包中本次已不存在的文件。
	newSet := map[string]bool{}
	for _, rel := range written {
		newSet[strings.ToLower(filepath.FromSlash(rel))] = true
	}
	if oldManifest != nil && strings.EqualFold(oldManifest.InstallDir, absDir) {
		for _, rel := range oldManifest.Files {
			if !newSet[strings.ToLower(filepath.FromSlash(rel))] {
				_ = os.Remove(filepath.Join(absDir, filepath.FromSlash(rel)))
			}
		}
	}
	// 确保清单包含卸载器本体（即使负载未显式列入也补充）。
	hasUninst := false
	for _, rel := range written {
		if strings.EqualFold(rel, "Uninstall.exe") {
			hasUninst = true
		}
	}
	if !hasUninst {
		if _, serr := os.Stat(filepath.Join(absDir, "Uninstall.exe")); serr == nil {
			written = append(written, "Uninstall.exe")
		}
	}

	emitStep(onProgress, 90, "系统集成", "正在写入环境变量与右键菜单")
	var added []string
	added, err = sys.applyRegistry(opts, absDir, version, uint32(totalBytes/1024))
	if err == nil && opts.AddToPath {
		_, err = sys.updateUserPath(absDir, false)
	}
	if err != nil {
		return nil, fmt.Errorf("写入系统集成信息失败：%w", err)
	}
	if err := sys.applyShortcuts(opts, absDir); err != nil {
		_ = sys.removeRegistry(added)
		rollbackCreated(created, absDir)
		return nil, err
	}

	sort.Strings(written)
	m := &Manifest{
		Version:         version,
		InstallDir:      absDir,
		Options:         opts,
		Files:           written,
		ExtensionsAdded: added,
	}
	if err := sys.saveManifest(m); err != nil {
		return nil, fmt.Errorf("保存安装清单失败：%w", err)
	}
	emitStep(onProgress, 100, "安装完成", "GlesCode 已准备就绪")
	return m, nil
}

func rollbackCreated(created []string, root string) {
	for i := len(created) - 1; i >= 0; i-- {
		_ = os.Remove(created[i])
	}
	removeEmptyDirs(root)
}

func removeEmptyDirs(root string) {
	var dirs []string
	_ = filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
		if err == nil && d.IsDir() && !strings.EqualFold(filepath.Clean(p), filepath.Clean(root)) {
			dirs = append(dirs, p)
		}
		return nil
	})
	sort.Slice(dirs, func(i, j int) bool { return len(dirs[i]) > len(dirs[j]) })
	for _, d := range dirs {
		_ = os.Remove(d)
	}
}

// Uninstall 移除程序文件、注册表、PATH 与快捷方式；是否删除用户数据由 uopts 决定。
func Uninstall(ctx context.Context, sys *System, fallbackDir string, uopts UninstallOptions, onProgress func(Progress)) (string, error) {
	m, _ := sys.loadManifest()
	dir := ""
	if m != nil {
		dir = m.InstallDir
	}
	if dir == "" {
		dir = fallbackDir
	}
	if dir == "" {
		return "", errors.New("未找到安装记录，无法确认卸载目录")
	}
	_ = ctx

	emitStep(onProgress, 5, "关闭进程", "正在关闭正在运行的 GlesCode")
	_ = CloseRunningProcesses(dir)

	emitStep(onProgress, 18, "移除快捷方式", "正在清理桌面与开始菜单快捷方式")
	sys.removeShortcuts()

	emitStep(onProgress, 32, "清理注册表", "正在移除右键菜单、文件关联与卸载项")
	var exts []string
	if m != nil {
		exts = m.ExtensionsAdded
	}
	_ = sys.removeRegistry(exts)
	_, _ = sys.updateUserPath(dir, true)

	emitStep(onProgress, 52, "删除程序文件", "正在清理运行时与程序文件")
	var targets []string
	if m != nil {
		for _, rel := range m.Files {
			targets = append(targets, filepath.Join(dir, filepath.FromSlash(rel)))
		}
	}
	targets = append(targets, filepath.Join(dir, "runtime"), filepath.Join(dir, "notices"))
	for _, t := range targets {
		if strings.EqualFold(filepath.Base(t), "Uninstall.exe") {
			continue // 当前正在运行的卸载器留待自删脚本删除
		}
		_ = os.RemoveAll(t)
	}
	removeEmptyDirs(dir)

	emitStep(onProgress, 78, "清理安装记录", "正在移除安装清单")
	_ = os.Remove(sys.manifestPath())

	if uopts.DeleteUserData {
		emitStep(onProgress, 88, "删除个人数据", "正在删除扩展、配置与缓存数据")
		_ = os.RemoveAll(sys.userDataDir())
	}
	emitStep(onProgress, 100, "卸载完成", "GlesCode 已从计算机移除")
	return dir, nil
}
