package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"

	"golang.org/x/sys/windows/registry"

	"glescode/installer"
)

func TestParseArgsTrimsQuotes(t *testing.T) {
	silent, dir := parseArgs([]string{"/S", `/D="D:\My Apps\GlesCode"`})
	if !silent || dir != `D:\My Apps\GlesCode` {
		t.Fatalf("parseArgs = (%v, %q), want (true, D:\\My Apps\\GlesCode)", silent, dir)
	}
	silent, dir = parseArgs([]string{"-d=C:\\Custom\\GlesCode"})
	if silent || dir != `C:\Custom\GlesCode` {
		t.Fatalf("parseArgs = (%v, %q), want (false, C:\\Custom\\GlesCode)", silent, dir)
	}
}

func TestResolveSilentOptionsKeepsExistingDir(t *testing.T) {
	tmp := t.TempDir()
	local := filepath.Join(tmp, "Local")
	customDir := filepath.Join(tmp, "Custom", "GlesCode")
	manifestDir := filepath.Join(local, installer.AppUserDataName)
	if err := os.MkdirAll(manifestDir, 0700); err != nil {
		t.Fatal(err)
	}
	m := installer.Manifest{
		Version:    "0.1.0",
		InstallDir: customDir,
		Options: installer.Options{
			Dir:             customDir,
			AddToPath:       false,
			ContextMenu:     true,
			FileAssoc:       false,
			DesktopShortcut: false,
		},
		Files: []string{"GlesCode.exe", "Uninstall.exe"},
	}
	raw, _ := json.Marshal(m)
	if err := os.WriteFile(filepath.Join(manifestDir, "install.json"), raw, 0600); err != nil {
		t.Fatal(err)
	}
	sys := &installer.System{
		Root:         registry.CURRENT_USER,
		RegBase:      `Software\GlesCodeTests\NonexistentSetupTest`,
		LocalAppData: local,
		AppData:      filepath.Join(tmp, "Roaming"),
	}

	got := resolveSilentOptions(sys, "")
	if got.Dir != customDir {
		t.Fatalf("silent upgrade lost existing dir: got %q, want %q", got.Dir, customDir)
	}
	if got.AddToPath || !got.ContextMenu || got.FileAssoc || got.DesktopShortcut {
		t.Fatalf("silent upgrade lost existing options: %+v", got)
	}

	override := filepath.Join(tmp, "NewDir")
	gotOverride := resolveSilentOptions(sys, override)
	if gotOverride.Dir != override {
		t.Fatalf("explicit /D not applied: got %q, want %q", gotOverride.Dir, override)
	}
}
