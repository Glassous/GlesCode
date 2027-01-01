package installer

import (
	"encoding/base64"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"unicode/utf16"

	"golang.org/x/sys/windows"
)

func psQuote(s string) string {
	return "'" + strings.ReplaceAll(s, "'", "''") + "'"
}

func (s *System) desktopDir() (string, error) {
	if s.DesktopDir != "" {
		return s.DesktopDir, nil
	}
	// 使用原生 Win32 UTF-16 API，避免中文用户名下 PowerShell 控制台代码页乱码。
	return windows.KnownFolderPath(windows.FOLDERID_Desktop, 0)
}

func powershell(script string) ([]byte, error) {
	words := utf16.Encode([]rune(script))
	buf := make([]byte, len(words)*2)
	for i, w := range words {
		buf[i*2] = byte(w)
		buf[i*2+1] = byte(w >> 8)
	}
	enc := base64.StdEncoding.EncodeToString(buf)
	cmd := exec.Command("powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", enc)
	cmd.SysProcAttr = &windows.SysProcAttr{HideWindow: true, CreationFlags: windows.CREATE_NO_WINDOW}
	return cmd.CombinedOutput()
}

func shortcutScript(pairs [][2]string, icon string) string {
	var b strings.Builder
	b.WriteString("$ErrorActionPreference='Stop'; $ws=New-Object -ComObject WScript.Shell; ")
	for _, p := range pairs {
		fmt.Fprintf(&b, "$l=$ws.CreateShortcut(%s); $l.TargetPath=%s; $l.WorkingDirectory=%s; $l.IconLocation=%s; $l.Description='GlesCode 代码编辑器'; $l.Save(); ",
			psQuote(p[0]), psQuote(p[1]), psQuote(filepath.Dir(p[1])), psQuote(icon))
	}
	return b.String()
}

func (s *System) applyShortcuts(opts Options, dir string) error {
	exe := filepath.Join(dir, AppName+".exe")
	uninst := filepath.Join(dir, "Uninstall.exe")
	icon := exe + ",0"
	startDir := s.startMenuDir()
	if err := os.MkdirAll(startDir, 0700); err != nil {
		return err
	}
	var deskLink string
	if opts.DesktopShortcut {
		desk, err := s.desktopDir()
		if err != nil || desk == "" {
			return fmt.Errorf("获取桌面目录失败：%w", err)
		}
		if err := os.MkdirAll(desk, 0700); err != nil {
			return err
		}
		deskLink = filepath.Join(desk, AppName+".lnk")
	} else if desk, err := s.desktopDir(); err == nil && desk != "" {
		_ = os.Remove(filepath.Join(desk, AppName+".lnk"))
	}
	// WScript.Shell 在非中文 Windows 代码页上可能无法直接保存中文文件名。
	// 先生成 ASCII 名称的临时快捷方式，再通过 Go 的 Unicode 文件 API 重命名。
	tmp, err := os.CreateTemp(startDir, "gles-uninstall-*.lnk")
	if err != nil {
		return err
	}
	tmpLink := tmp.Name()
	_ = tmp.Close()
	defer os.Remove(tmpLink)
	if err := os.Remove(tmpLink); err != nil {
		return err
	}
	pairs := [][2]string{
		{filepath.Join(startDir, "GlesCode.lnk"), exe},
		{tmpLink, uninst},
	}
	if opts.DesktopShortcut && deskLink != "" {
		pairs = append(pairs, [2]string{deskLink, exe})
	}
	if out, err := powershell(shortcutScript(pairs, icon)); err != nil {
		return fmt.Errorf("创建快捷方式失败：%w（%s）", err, strings.TrimSpace(string(out)))
	}
	if err := os.Rename(tmpLink, filepath.Join(startDir, "卸载 GlesCode.lnk")); err != nil {
		return fmt.Errorf("重命名卸载快捷方式失败：%w", err)
	}
	return nil
}

func (s *System) removeShortcuts() {
	startDir := s.startMenuDir()
	_ = os.Remove(filepath.Join(startDir, "GlesCode.lnk"))
	_ = os.Remove(filepath.Join(startDir, "卸载 GlesCode.lnk"))
	_ = os.Remove(startDir) // 只移除空目录，保留用户新增的快捷方式。
	if desk, err := s.desktopDir(); err == nil && desk != "" {
		_ = os.Remove(filepath.Join(desk, AppName+".lnk"))
	}
}
