package installer

import (
	"encoding/base64"
	"encoding/json"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"
	"unicode/utf16"

	"golang.org/x/sys/windows"
)

func (s *System) loadManifest() (*Manifest, error) {
	b, err := os.ReadFile(s.manifestPath())
	if err != nil {
		return nil, err
	}
	var m Manifest
	if err := json.Unmarshal(b, &m); err != nil {
		return nil, err
	}
	return &m, nil
}

func (s *System) saveManifest(m *Manifest) error {
	if err := os.MkdirAll(s.userDataDir(), 0700); err != nil {
		return err
	}
	b, err := json.MarshalIndent(m, "", "  ")
	if err != nil {
		return err
	}
	f, err := os.CreateTemp(s.userDataDir(), ".install-*.tmp")
	if err != nil {
		return err
	}
	tmp := f.Name()
	defer os.Remove(tmp)
	_, writeErr := f.Write(b)
	if err := errors.Join(writeErr, f.Close()); err != nil {
		return err
	}
	// 替换失败时保留原清单。
	return os.Rename(tmp, s.manifestPath())
}

func runDetachedPowerShell(script string) {
	words := utf16.Encode([]rune(script))
	buf := make([]byte, len(words)*2)
	for i, w := range words {
		buf[i*2] = byte(w)
		buf[i*2+1] = byte(w >> 8)
	}
	enc := base64.StdEncoding.EncodeToString(buf)
	cmd := exec.Command("powershell.exe", "-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-EncodedCommand", enc)
	cmd.Dir = os.TempDir()
	cmd.SysProcAttr = &syscall.SysProcAttr{
		HideWindow: true,
		// GUI 进程启动控制台子进程时必须用 CREATE_NO_WINDOW；DETACHED_PROCESS 会导致 PowerShell 初始化失败直接退出。
		CreationFlags: windows.CREATE_NO_WINDOW,
	}
	if cmd.Start() == nil {
		_ = cmd.Process.Release()
	}
}

// ExistingInstall 读取现有清单，或回退到卸载注册表中的安装目录。
func (s *System) ExistingInstall() (*Manifest, string) {
	m, err := s.loadManifest()
	if err == nil && m.InstallDir != "" {
		return m, m.InstallDir
	}
	if loc, ok := s.installedLocation(); ok {
		return m, loc
	}
	return m, ""
}

// ScheduleSelfDelete 等待卸载器退出，仅移除卸载器本体和已空的安装根目录。
// 不使用递归删除：用户添加的文件和目录必须保留。
func ScheduleSelfDelete(dir string, deleteUserData bool) {
	if !filepath.IsAbs(dir) || filepath.Dir(dir) == dir || checkNoReparse(dir) != nil {
		return
	}
	exe := filepath.Join(dir, "Uninstall.exe")
	if err := checkNoReparse(exe); err != nil {
		return
	}
	ps := `$exe = ` + psQuote(exe) + `; $dir = ` + psQuote(dir) + `; ` +
		`for ($i = 0; $i -lt 15; $i++) { Start-Sleep -Milliseconds 600; ` +
		`try { [System.IO.File]::Delete($exe); break } catch { continue } }; ` +
		`try { [System.IO.Directory]::Delete($dir, $false) } catch { }`
	// 个人数据仅在用户显式勾选时重试清理（GUI 退出前可能仍被占用）。
	if deleteUserData {
		sys := DefaultSystem()
		data := sys.userDataDir()
		if sys.LocalAppData != "" && filepath.IsAbs(data) && !pathInside(dir, data) && !pathInside(data, dir) && checkNoReparse(data) == nil {
			ps += `; $data = ` + psQuote(data) + `; for ($i = 0; $i -lt 15; $i++) { Start-Sleep -Milliseconds 600; try { if ([System.IO.Directory]::Exists($data)) { [System.IO.Directory]::Delete($data, $true) }; break } catch { continue } }`
		}
	}
	runDetachedPowerShell(ps)
}
