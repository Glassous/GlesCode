package installer

import (
	"encoding/base64"
	"encoding/json"
	"os"
	"os/exec"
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
	tmp := s.manifestPath() + ".tmp"
	if err := os.WriteFile(tmp, b, 0600); err != nil {
		return err
	}
	if err := os.Rename(tmp, s.manifestPath()); err != nil {
		_ = os.Remove(s.manifestPath())
		err = os.Rename(tmp, s.manifestPath())
	}
	return err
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

// ScheduleSelfDelete 启动分离进程，待卸载器退出后删除安装目录（含 Uninstall.exe）。
func ScheduleSelfDelete(dir string, extraPaths ...string) {
	ps := `$items = @(` + psQuote(dir)
	for _, p := range extraPaths {
		ps += `, ` + psQuote(p)
	}
	ps += `); foreach ($item in $items) { for ($i = 0; $i -lt 15; $i++) { Start-Sleep -Milliseconds 600; try { Remove-Item -LiteralPath $item -Recurse -Force -ErrorAction Stop } catch { continue }; if (-not (Test-Path -LiteralPath $item)) { break } } }`
	runDetachedPowerShell(ps)
}
