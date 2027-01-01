package installer

import (
	"archive/zip"
	"bytes"
	"context"
	"crypto/rand"
	"encoding/hex"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"golang.org/x/sys/windows/registry"
)

func testSystem(t *testing.T) *System {
	t.Helper()
	suffix := make([]byte, 8)
	_, _ = rand.Read(suffix)
	leaf := "t_" + hex.EncodeToString(suffix)
	base := `Software\GlesCodeTests\` + leaf
	key, _, err := registry.CreateKey(registry.CURRENT_USER, base, registry.ALL_ACCESS)
	if err != nil {
		t.Fatalf("create temp reg key: %v", err)
	}
	key.Close()
	t.Cleanup(func() {
		pk, err := registry.OpenKey(registry.CURRENT_USER, `Software\GlesCodeTests`, 0x10000|registry.ENUMERATE_SUB_KEYS)
		if err == nil {
			_ = deleteTreeAt(pk, leaf)
			pk.Close()
		}
		// 仅在父键为空时删除测试根键，不影响并发测试。
		_ = registry.DeleteKey(registry.CURRENT_USER, `Software\GlesCodeTests`)
	})
	dir := t.TempDir()
	return &System{
		Root:          registry.CURRENT_USER,
		RegBase:       base,
		LocalAppData:  filepath.Join(dir, "Local"),
		AppData:       filepath.Join(dir, "Roaming"),
		DesktopDir:    filepath.Join(dir, "Desktop"),
		SkipBroadcast: true,
	}
}

func TestAddRemovePathEntry(t *testing.T) {
	env := `%USERPROFILE%\bin;C:\Tools;D:\GlesCode\`
	got, ok := AddPathEntry(env, `d:\glescode`)
	if ok || got != env {
		t.Fatalf("expected no duplicate, got %q changed=%v", got, ok)
	}
	got, ok = AddPathEntry(env, `C:\Tools\sub`)
	if !ok || got != env+`;C:\Tools\sub` {
		t.Fatalf("unexpected add: %q %v", got, ok)
	}
	got, ok = RemovePathEntry(got, `c:\tools\`)
	if !ok || strings.Contains(strings.ToLower(got), `c:\tools;`) || !strings.Contains(got, `%USERPROFILE%\bin`) {
		t.Fatalf("remove damaged other entries: %q", got)
	}
	if !strings.Contains(got, `D:\GlesCode`) {
		t.Fatalf("remove removed wrong entry: %q", got)
	}
}

func TestUserPathPreservesExpandString(t *testing.T) {
	s := testSystem(t)
	k, err := s.createKey(EnvironmentRel)
	if err != nil {
		t.Fatal(err)
	}
	k.SetExpandStringValue("Path", `%USERPROFILE%\custom;C:\Windows`)
	k.Close()

	if _, err := s.updateUserPath(`C:\Apps\GlesCode`, false); err != nil {
		t.Fatal(err)
	}
	k, _ = s.createKey(EnvironmentRel)
	val, typ, err := k.GetStringValue("Path")
	k.Close()
	if err != nil || typ != registry.EXPAND_SZ {
		t.Fatalf("expected REG_EXPAND_SZ, got type=%d err=%v", typ, err)
	}
	if !strings.HasPrefix(val, `%USERPROFILE%\custom;`) || !strings.HasSuffix(val, `;C:\Apps\GlesCode`) {
		t.Fatalf("unexpected PATH: %q", val)
	}
	if _, err := s.updateUserPath(`C:\Apps\GlesCode`, true); err != nil {
		t.Fatal(err)
	}
	k, _ = s.createKey(EnvironmentRel)
	val, _, _ = k.GetStringValue("Path")
	k.Close()
	if strings.Contains(strings.ToLower(val), "glescode") || !strings.Contains(val, "%USERPROFILE%") {
		t.Fatalf("unexpected PATH after remove: %q", val)
	}
}

func TestRegistryIntegrationAndCleanup(t *testing.T) {
	s := testSystem(t)
	// 预置模拟 HKLM 默认关联与另一个程序的值，验证绝不被覆盖。
	pre, err := s.createKey(`Software\Classes\.py`)
	if err != nil {
		t.Fatal(err)
	}
	pre.SetStringValue("", "Python.File")
	pre.Close()
	ow, err := s.createKey(`Software\Classes\.py\OpenWithProgids`)
	if err != nil {
		t.Fatal(err)
	}
	ow.SetStringValue("OtherProg", "keep")
	ow.Close()

	dir := filepath.Join(t.TempDir(), "App")
	_ = os.MkdirAll(dir, 0755)
	opts := Options{Dir: dir, AddToPath: true, ContextMenu: true, FileAssoc: true, DesktopShortcut: true}
	added, err := s.applyRegistry(opts, dir, "0.1.0", 12345)
	if err != nil {
		t.Fatalf("applyRegistry: %v", err)
	}
	if len(added) != len(CodeExtensions) {
		t.Fatalf("expected %d exts, got %d", len(CodeExtensions), len(added))
	}

	uk, err := s.createKey(UninstallKeyRel)
	if err != nil {
		t.Fatal(err)
	}
	if v, _, _ := uk.GetStringValue("QuietUninstallString"); v != `"`+filepath.Join(dir, "Uninstall.exe")+`" /S` {
		t.Fatalf("unexpected QuietUninstallString: %q", v)
	}
	uk.Close()

	for _, rel := range []string{DirShellKeyRel, DirBgShellKeyRel} {
		ck, err := s.createKey(rel + `\command`)
		if err != nil {
			t.Fatalf("missing %s\\command: %v", rel, err)
		}
		v, _, _ := ck.GetStringValue("")
		ck.Close()
		if !strings.Contains(v, filepath.Join(dir, "GlesCode.exe")) {
			t.Fatalf("unexpected command in %s: %q", rel, v)
		}
	}

	for _, rel := range []string{ProgIDKeyRel + `\shell\open\command`, AppClassKeyRel + `\shell\open\command`, DirShellKeyRel + `\command`} {
		ck, err := s.openKey(rel)
		if err != nil {
			t.Fatalf("missing shell open command key %s: %v", rel, err)
		}
		if v, _, _ := ck.GetStringValue(""); !strings.Contains(v, `" %1"`) && !strings.Contains(v, `"%1"`) {
			t.Fatalf("unexpected command value for %s: %q", rel, v)
		}
		ck.Close()
	}
	// 卸载清理后验证非空子键被递归删除，而其它程序关联值保留。
	if err := s.removeRegistry(added); err != nil {
		t.Fatal(err)
	}
	for _, rel := range []string{UninstallKeyRel, DirShellKeyRel, DirBgShellKeyRel, ProgIDKeyRel, AppClassKeyRel} {
		if k, err := s.openKey(rel); err == nil {
			k.Close()
			t.Fatalf("expected %s removed", rel)
		}
	}
	pre, err = s.openKey(`Software\Classes\.py`)
	if err != nil {
		t.Fatalf(".py key must remain: %v", err)
	}
	if v, _, _ := pre.GetStringValue(""); v != "Python.File" {
		t.Fatalf("default value of .py was modified: %q", v)
	}
	pre.Close()
	ow, err = s.openKey(`Software\Classes\.py\OpenWithProgids`)
	if err != nil {
		t.Fatalf("OpenWithProgids must remain: %v", err)
	}
	if v, _, err := ow.GetStringValue("OtherProg"); err != nil || v != "keep" {
		t.Fatalf("other prog value lost: %q %v", v, err)
	}
	if _, _, err := ow.GetStringValue(ProgID); err != registry.ErrNotExist {
		t.Fatalf("GlesCode.File value should be deleted, got %v", err)
	}
	ow.Close()
}

func TestUnsafeWindowsPathAliasesRejected(t *testing.T) {
	for _, name := range []string{"runtime/../LICENSE", "runtime/other.txt.", "runtime/other.txt ", "runtime//other.txt", "."} {
		if _, err := safeZipRel(name); err == nil {
			t.Errorf("unsafe path accepted: %q", name)
		}
	}
}

func TestZipSlipRejected(t *testing.T) {
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	for _, name := range []string{"ok.txt", "../evil.txt"} {
		w, _ := zw.Create(name)
		_, _ = w.Write([]byte("x"))
	}
	_ = zw.Close()
	dest := t.TempDir()
	_, err := new(payloadChanges).extractZip(context.Background(), buf.Bytes(), dest, nil)
	if err == nil {
		t.Fatal("expected zip slip to be rejected")
	}
	if _, err := os.Stat(filepath.Join(dest, "ok.txt")); !os.IsNotExist(err) {
		t.Fatal("must validate all entries before extracting")
	}
}

func makeTestPayload(t *testing.T) []byte {
	t.Helper()
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	files := map[string]string{
		"GlesCode.exe":      "exe",
		"Uninstall.exe":     "uninstaller",
		"runtime/node.exe":  "node",
		"notices/CodeOSS":   "license",
		"LICENSE":           "mit",
		"runtime/extra.txt": "temp",
	}
	for k, v := range files {
		w, _ := zw.Create(k)
		_, _ = w.Write([]byte(v))
	}
	_ = zw.Close()
	return buf.Bytes()
}

func TestInstallAndUninstallEndToEnd(t *testing.T) {
	s := testSystem(t)
	dir := filepath.Join(t.TempDir(), "Programs", "GlesCode")
	opts := Options{Dir: dir, AddToPath: true, ContextMenu: true, FileAssoc: true, DesktopShortcut: true}
	var lastPct int
	m, err := Install(context.Background(), s, opts, "0.1.0", makeTestPayload(t), false, func(p Progress) {
		lastPct = p.Percent
	})
	if err != nil {
		t.Fatalf("Install failed: %v", err)
	}
	if lastPct != 100 || m == nil {
		t.Fatalf("expected completion, got %v %+v", lastPct, m)
	}
	for _, f := range []string{"GlesCode.exe", "Uninstall.exe", `runtime\node.exe`, "LICENSE"} {
		if _, err := os.Stat(filepath.Join(dir, f)); err != nil {
			t.Fatalf("expected %s: %v", f, err)
		}
	}
	for _, lnk := range []string{"GlesCode.lnk", "卸载 GlesCode.lnk"} {
		if _, err := os.Stat(filepath.Join(s.startMenuDir(), lnk)); err != nil {
			t.Fatalf("missing start menu shortcut %s: %v", lnk, err)
		}
	}
	if _, err := os.Stat(filepath.Join(s.DesktopDir, "GlesCode.lnk")); err != nil {
		t.Fatalf("missing desktop shortcut: %v", err)
	}

	outDir, err := Uninstall(context.Background(), s, "", UninstallOptions{DeleteUserData: true}, nil)
	if err != nil {
		t.Fatalf("Uninstall failed: %v", err)
	}
	if !strings.EqualFold(outDir, dir) {
		t.Fatalf("unexpected uninstall dir %q", outDir)
	}
	// 程序文件被删除，仅 Uninstall.exe 留给自删脚本。
	for _, f := range []string{"GlesCode.exe", `runtime\node.exe`, "LICENSE"} {
		if _, err := os.Stat(filepath.Join(dir, f)); !os.IsNotExist(err) {
			t.Fatalf("expected %s deleted, err=%v", f, err)
		}
	}
	if _, err := os.Stat(s.userDataDir()); !os.IsNotExist(err) {
		t.Fatalf("expected user data dir deleted, err=%v", err)
	}
	if s.RemainingShortcutsForTest() {
		t.Fatal("shortcuts not removed")
	}
}

func (s *System) RemainingShortcutsForTest() bool {
	_, err := os.Stat(s.startMenuDir())
	return err == nil
}

func TestValidateInstallDir(t *testing.T) {
	if err := ValidateInstallDir(`C:\`); err == nil {
		t.Fatal("root dir must be rejected")
	}
	if err := ValidateInstallDir(`relative\path`); err == nil {
		t.Fatal("relative dir must be rejected")
	}
	if err := ValidateInstallDir(filepath.Join(os.Getenv("SystemRoot"), "sub-test")); err == nil {
		t.Fatal("system dir must be rejected")
	}
}

func writeSentinel(t *testing.T, path string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("keep"), 0600); err != nil {
		t.Fatal(err)
	}
}

func assertSentinel(t *testing.T, path string) {
	t.Helper()
	if b, err := os.ReadFile(path); err != nil || string(b) != "keep" {
		t.Fatalf("unowned file damaged: %s: %q %v", path, b, err)
	}
}

func TestRejectNonemptyInstallRoot(t *testing.T) {
	s := testSystem(t)
	dir := filepath.Join(t.TempDir(), "shared")
	keep := filepath.Join(dir, "unrelated.txt")
	writeSentinel(t, keep)
	if _, err := Install(context.Background(), s, Options{Dir: dir}, "0.1.0", makeTestPayload(t), false, nil); err == nil {
		t.Fatal("nonempty new directory accepted")
	}
	assertSentinel(t, keep)
	if _, err := os.Stat(filepath.Join(dir, "GlesCode.exe")); !os.IsNotExist(err) {
		t.Fatal("install started before directory validation")
	}
}

func TestUpgradeAndUninstallPreserveUnownedFiles(t *testing.T) {
	s := testSystem(t)
	dir := filepath.Join(t.TempDir(), "GlesCode")
	if _, err := Install(context.Background(), s, Options{Dir: dir}, "0.1.0", makeTestPayload(t), false, nil); err != nil {
		t.Fatal(err)
	}
	keeps := []string{filepath.Join(dir, "notes.txt"), filepath.Join(dir, "runtime", "user.txt"), filepath.Join(dir, "notices", "local.txt"), filepath.Join(s.userDataDir(), "settings.json")}
	for _, path := range keeps {
		writeSentinel(t, path)
	}
	if _, err := Install(context.Background(), s, Options{Dir: dir}, "0.1.1", makeTestPayload(t), false, nil); err != nil {
		t.Fatal(err)
	}
	if _, err := Uninstall(context.Background(), s, dir, UninstallOptions{}, nil); err != nil {
		t.Fatal(err)
	}
	for _, path := range keeps {
		assertSentinel(t, path)
	}
	if _, err := os.Stat(filepath.Join(dir, "runtime", "node.exe")); !os.IsNotExist(err) {
		t.Fatal("owned runtime file not cleaned")
	}
	ScheduleSelfDelete(dir, false)
	waitSelfDelete(t, filepath.Join(dir, "Uninstall.exe"))
	for _, path := range keeps {
		assertSentinel(t, path)
	}
}

func TestUninstallRequiresMatchingManifest(t *testing.T) {
	s := testSystem(t)
	dir := filepath.Join(t.TempDir(), "GlesCode")
	keep := filepath.Join(dir, "runtime", "user.txt")
	writeSentinel(t, keep)
	if _, err := Uninstall(context.Background(), s, dir, UninstallOptions{}, nil); err == nil {
		t.Fatal("uninstall without manifest accepted")
	}
	assertSentinel(t, keep)
	if err := s.saveManifest(&Manifest{InstallDir: dir, Files: []string{"Uninstall.exe", "../other.txt"}}); err != nil {
		t.Fatal(err)
	}
	outside := filepath.Join(filepath.Dir(dir), "other.txt")
	writeSentinel(t, outside)
	if _, err := Uninstall(context.Background(), s, filepath.Join(t.TempDir(), "other"), UninstallOptions{}, nil); err == nil {
		t.Fatal("mismatched path accepted")
	}
	if _, err := Uninstall(context.Background(), s, dir, UninstallOptions{}, nil); err == nil {
		t.Fatal("traversal manifest accepted")
	}
	assertSentinel(t, outside)
	assertSentinel(t, keep)
}

func waitSelfDelete(t *testing.T, path string) {
	t.Helper()
	deadline := time.Now().Add(20 * time.Second)
	for time.Now().Before(deadline) {
		if _, err := os.Stat(path); os.IsNotExist(err) {
			return
		}
		time.Sleep(300 * time.Millisecond)
	}
	t.Fatalf("path not removed: %s", path)
}

func TestScheduleSelfDelete(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "SelfDel")
	writeSentinel(t, filepath.Join(dir, "Uninstall.exe"))
	ScheduleSelfDelete(dir, false)
	waitSelfDelete(t, dir)
}

func TestUpgradeRejectsUnownedFileCollision(t *testing.T) {
	s := testSystem(t)
	dir := filepath.Join(t.TempDir(), "GlesCode")
	if _, err := Install(context.Background(), s, Options{Dir: dir}, "0.1.0", makeTestPayload(t), false, nil); err != nil {
		t.Fatal(err)
	}
	keep := filepath.Join(dir, "runtime", "new.txt")
	writeSentinel(t, keep)
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	w, _ := zw.Create("runtime/new.txt")
	_, _ = w.Write([]byte("replacement"))
	_ = zw.Close()
	if _, err := Install(context.Background(), s, Options{Dir: dir}, "0.1.1", buf.Bytes(), false, nil); err == nil {
		t.Fatal("upgrade overwrote unowned file")
	}
	assertSentinel(t, keep)
}

func TestUpgradePreservesExternalHardLink(t *testing.T) {
	s := testSystem(t)
	root := t.TempDir()
	dir := filepath.Join(root, "App")
	install := func() {
		t.Helper()
		if _, err := Install(context.Background(), s, Options{Dir: dir}, "1", makeTestPayload(t), false, nil); err != nil {
			t.Fatal(err)
		}
	}
	install()
	outside := filepath.Join(root, "notes.txt")
	writeSentinel(t, outside)
	target := filepath.Join(dir, "GlesCode.exe")
	if err := os.Remove(target); err != nil {
		t.Fatal(err)
	}
	if err := os.Link(outside, target); err != nil {
		t.Fatal(err)
	}
	install()
	assertSentinel(t, outside)
	if b, err := os.ReadFile(target); err != nil || string(b) != "exe" {
		t.Fatalf("replacement: %q %v", b, err)
	}
}

func TestManifestFailureAllowsRetry(t *testing.T) {
	s := testSystem(t)
	dir := filepath.Join(t.TempDir(), "App")
	opts := Options{Dir: dir, AddToPath: true, DesktopShortcut: true}
	install := func(version string) error {
		_, err := Install(context.Background(), s, opts, version, makeTestPayload(t), false, nil)
		return err
	}
	// 清单目标被目录占用，解压成功后无法提交清单。
	if err := os.MkdirAll(s.manifestPath(), 0700); err != nil {
		t.Fatal(err)
	}
	if err := install("1"); err == nil || !strings.Contains(err.Error(), "保存安装清单失败") {
		t.Fatalf("expected manifest error: %v", err)
	}
	if files, err := os.ReadDir(dir); (err != nil && !os.IsNotExist(err)) || len(files) != 0 {
		t.Fatalf("install residue: %v %v", files, err)
	}
	if _, ok := s.installedLocation(); ok || s.RemainingShortcutsForTest() {
		t.Fatal("unexpected system integration")
	}
	if err := os.Remove(s.manifestPath()); err != nil {
		t.Fatal(err)
	}
	if err := install("1"); err != nil {
		t.Fatal(err)
	}

	// 覆盖安装时清单只读，原文件和旧清单都必须保留。
	target := filepath.Join(dir, "GlesCode.exe")
	writeSentinel(t, target)
	if err := os.Chmod(s.manifestPath(), 0400); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Chmod(s.manifestPath(), 0600) })
	if err := install("2"); err == nil || !strings.Contains(err.Error(), "保存安装清单失败") {
		t.Fatalf("expected upgrade error: %v", err)
	}
	assertSentinel(t, target)
	if m, err := s.loadManifest(); err != nil || m.Version != "1" {
		t.Fatalf("old manifest: %v %v", m, err)
	}
	if err := os.Chmod(s.manifestPath(), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := Uninstall(context.Background(), s, dir, UninstallOptions{}, nil); err != nil {
		t.Fatal(err)
	}
}

func TestValidateInstallDirNoSideEffects(t *testing.T) {
	s := testSystem(t)
	base := t.TempDir()
	target := filepath.Join(base, "nested", "new-dir", "GlesCode")
	if err := validateInstallDir(s, target); err != nil {
		t.Fatalf("validateInstallDir failed on new nested dir: %v", err)
	}
	if _, err := os.Stat(filepath.Join(base, "nested")); !os.IsNotExist(err) {
		t.Fatalf("validateInstallDir left directory behind: %v", err)
	}
}

func TestUpgradeTogglePathAndMoveDir(t *testing.T) {
	s := testSystem(t)
	dirA := filepath.Join(t.TempDir(), "GlesA")
	dirB := filepath.Join(t.TempDir(), "GlesB")
	payload := makeTestPayload(t)

	readPath := func() string {
		t.Helper()
		k, err := s.openKey(EnvironmentRel)
		if err != nil {
			return ""
		}
		defer k.Close()
		v, _, _ := k.GetStringValue("Path")
		return v
	}

	if _, err := Install(context.Background(), s, Options{Dir: dirA, AddToPath: true}, "0.1.0", payload, false, nil); err != nil {
		t.Fatal(err)
	}
	if got := readPath(); !strings.Contains(strings.ToLower(got), strings.ToLower(dirA)) {
		t.Fatalf("expected dirA in PATH, got %q", got)
	}

	// 同目录覆盖安装取消 AddToPath，应移除旧 PATH 条目。
	if _, err := Install(context.Background(), s, Options{Dir: dirA, AddToPath: false}, "0.1.1", payload, false, nil); err != nil {
		t.Fatal(err)
	}
	if got := readPath(); strings.Contains(strings.ToLower(got), strings.ToLower(dirA)) {
		t.Fatalf("expected dirA removed from PATH, got %q", got)
	}

	// 恢复 dirA PATH 后跨目录安装到 dirB，应清理旧 dirA 并写入 dirB。
	if _, err := Install(context.Background(), s, Options{Dir: dirA, AddToPath: true}, "0.1.2", payload, false, nil); err != nil {
		t.Fatal(err)
	}
	if _, err := Install(context.Background(), s, Options{Dir: dirB, AddToPath: true}, "0.1.3", payload, false, nil); err != nil {
		t.Fatal(err)
	}
	got := strings.ToLower(readPath())
	if strings.Contains(got, strings.ToLower(dirA)) {
		t.Fatalf("old dirA still in PATH after moving install: %q", got)
	}
	if !strings.Contains(got, strings.ToLower(dirB)) {
		t.Fatalf("new dirB missing from PATH: %q", got)
	}
}

func TestProgIDDefaultIconAndCleanup(t *testing.T) {
	s := testSystem(t)
	dir := filepath.Join(t.TempDir(), "App")
	_ = os.MkdirAll(dir, 0755)
	added, err := s.applyRegistry(Options{Dir: dir, FileAssoc: true}, dir, "0.1.0", 1024)
	if err != nil {
		t.Fatal(err)
	}
	dk, err := s.openKey(ProgIDKeyRel + `\DefaultIcon`)
	if err != nil {
		t.Fatalf("missing DefaultIcon key: %v", err)
	}
	val, _, err := dk.GetStringValue("")
	dk.Close()
	want := filepath.Join(dir, "GlesCode.exe") + ",0"
	if err != nil || val != want {
		t.Fatalf("DefaultIcon = %q (err=%v), want %q", val, err, want)
	}
	if err := s.removeRegistry(added); err != nil {
		t.Fatal(err)
	}
	if k, err := s.openKey(ProgIDKeyRel + `\DefaultIcon`); err == nil {
		k.Close()
		t.Fatal("DefaultIcon key should be removed")
	}
}

func TestDesktopDirNativeAPI(t *testing.T) {
	s := DefaultSystem()
	desk, err := s.desktopDir()
	if err != nil || !filepath.IsAbs(desk) {
		t.Fatalf("desktopDir() = %q, err=%v", desk, err)
	}
}
