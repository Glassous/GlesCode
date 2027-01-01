//go:build windows

package folderpicker

import (
	"image/png"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/egoist/mygo/ui"
	"golang.org/x/sys/windows"
)

func makeSampleTree(t *testing.T) string {
	t.Helper()
	root := t.TempDir()
	for _, rel := range []string{
		".Resource",
		"_workspace",
		"@notes",
		"#archive",
		"alpha",
		"alpha/nested",
		"beta",
		"win-hidden",
	} {
		if err := os.MkdirAll(filepath.Join(root, rel), 0755); err != nil {
			t.Fatal(err)
		}
	}
	hiddenPath := filepath.Join(root, "win-hidden")
	if p, err := windows.UTF16PtrFromString(hiddenPath); err == nil {
		if err := windows.SetFileAttributes(p, windows.FILE_ATTRIBUTE_DIRECTORY|windows.FILE_ATTRIBUTE_HIDDEN); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(filepath.Join(root, "readme.txt"), []byte("hi"), 0600); err != nil {
		t.Fatal(err)
	}
	return root
}

func TestPathCrumbsAndCreateSubDir(t *testing.T) {
	labels, paths := pathCrumbs(`D:\Work\GlesCode\apps`)
	wantLabels := []string{`D:\`, "Work", "GlesCode", "apps"}
	wantPaths := []string{`D:\`, `D:\Work`, `D:\Work\GlesCode`, `D:\Work\GlesCode\apps`}
	if len(labels) != len(wantLabels) {
		t.Fatalf("labels=%v, want %v", labels, wantLabels)
	}
	for i := range wantLabels {
		if labels[i] != wantLabels[i] || paths[i] != wantPaths[i] {
			t.Fatalf("crumb[%d] = (%q, %q), want (%q, %q)", i, labels[i], paths[i], wantLabels[i], wantPaths[i])
		}
	}

	root := t.TempDir()
	if _, err := createSubDir(root, "bad:name"); err == nil {
		t.Fatal("expected invalid folder name rejected")
	}
	if _, err := createSubDir(root, "trailing."); err == nil {
		t.Fatal("expected trailing dot rejected")
	}
	created, err := createSubDir(root, "new-project")
	if err != nil {
		t.Fatalf("createSubDir failed: %v", err)
	}
	if st, err := os.Stat(created); err != nil || !st.IsDir() {
		t.Fatalf("created dir missing: %v", err)
	}
	if _, err := createSubDir(root, "new-project"); err == nil {
		t.Fatal("expected duplicate folder name rejected")
	}
}

func TestFolderPickerUIInteractions(t *testing.T) {
	root := makeSampleTree(t)
	var confirmed string
	cancelled := false

	st := newState(root, "打开文件夹", func(dir string) {
		confirmed = dir
	}, func() {
		cancelled = true
	})

	tt := ui.NewTester(st.view, 840, 560)
	tt.Frame()

	// 初始应正常显示带符号开头的普通文件夹（如 .Resource / _workspace / @notes / #archive）以及 alpha / beta，
	// 仅隐藏带 Windows FILE_ATTRIBUTE_HIDDEN 属性的目录，且不显示普通文件。
	for _, name := range []string{".Resource", "_workspace", "@notes", "#archive", "alpha", "beta"} {
		if !tt.HasText(name) {
			t.Fatalf("expected visible subdir %q, texts=%v", name, tt.Texts())
		}
	}
	if tt.HasText("win-hidden") {
		t.Fatal("Windows hidden-attribute dir should be excluded by default")
	}
	if tt.HasText("readme.txt") {
		t.Fatal("regular files must not be shown in folder picker")
	}

	// 勾选“显示隐藏文件夹”后应出现 win-hidden。
	if err := tt.Click("显示隐藏文件夹"); err != nil {
		t.Fatalf("toggle hidden checkbox: %v", err)
	}
	if !tt.HasText("win-hidden") {
		t.Fatal("expected win-hidden after enabling showHidden")
	}

	// 单击选中 alpha，点击确认按钮应选中 alpha。
	if err := tt.Click("alpha"); err != nil {
		t.Fatalf("click alpha: %v", err)
	}
	if got := st.targetDir(); !strings.EqualFold(got, filepath.Join(root, "alpha")) {
		t.Fatalf("targetDir after selecting alpha = %q", got)
	}

	// 双击 alpha（两次点击间隔短于双击阈值）进入子目录。
	tt.Advance(50 * time.Millisecond)
	if err := tt.Click("alpha"); err != nil {
		t.Fatalf("second click alpha: %v", err)
	}
	if !strings.EqualFold(st.currentDir, filepath.Join(root, "alpha")) {
		t.Fatalf("expected currentDir to enter alpha, got %q", st.currentDir)
	}
	if !tt.HasText("nested") {
		t.Fatal("expected nested folder inside alpha")
	}

	// 点击“返回”回到 root，再点击“前进”回到 alpha，再点击“上一级”回到 root。
	if err := tt.Click("返回"); err != nil {
		t.Fatalf("click back: %v", err)
	}
	if !strings.EqualFold(st.currentDir, root) {
		t.Fatalf("expected back to root, got %q", st.currentDir)
	}
	if err := tt.Click("前进"); err != nil {
		t.Fatalf("click forward: %v", err)
	}
	if !strings.EqualFold(st.currentDir, filepath.Join(root, "alpha")) {
		t.Fatalf("expected forward to alpha, got %q", st.currentDir)
	}
	if err := tt.Click("上一级"); err != nil {
		t.Fatalf("click up: %v", err)
	}
	if !strings.EqualFold(st.currentDir, root) {
		t.Fatalf("expected up to root, got %q", st.currentDir)
	}

	// 筛选搜索框输入 "bet" 仅保留 beta。
	if err := tt.Click("筛选当前文件夹"); err != nil {
		t.Fatalf("focus search: %v", err)
	}
	tt.Type("bet")
	if !tt.HasText("beta") || tt.HasText("alpha") {
		t.Fatalf("search filter failed, filtered=%+v", st.filtered)
	}

	// 清空搜索后测试“新建文件夹”弹窗。
	st.search = ""
	st.applyFilter(false)
	tt.Frame()

	if err := tt.Click("新建文件夹"); err != nil {
		t.Fatalf("open new folder modal: %v", err)
	}
	tt.Type("gamma")
	if err := tt.Click("创建"); err != nil {
		t.Fatalf("submit new folder: %v", err)
	}
	if _, err := os.Stat(filepath.Join(root, "gamma")); err != nil {
		t.Fatalf("expected gamma created on disk: %v", err)
	}
	if got := st.targetDir(); !strings.EqualFold(got, filepath.Join(root, "gamma")) {
		t.Fatalf("newly created folder should be selected, got %q", got)
	}

	// 点击确认按钮返回选中目录。
	if err := tt.Click("打开文件夹"); err != nil {
		t.Fatalf("click confirm: %v", err)
	}
	if !strings.EqualFold(confirmed, filepath.Join(root, "gamma")) {
		t.Fatalf("confirmed = %q, want %q", confirmed, filepath.Join(root, "gamma"))
	}

	// 取消按钮触发 onCancel。
	if err := tt.Click("取消"); err != nil {
		t.Fatalf("click cancel: %v", err)
	}
	if !cancelled {
		t.Fatal("expected onCancel triggered")
	}
}

func TestFolderPickerRenderPreview(t *testing.T) {
	outDir := os.Getenv("GLES_PICKER_PREVIEW_DIR")
	if outDir == "" {
		t.Skip("set GLES_PICKER_PREVIEW_DIR to dump preview PNGs")
	}
	root := makeSampleTree(t)
	st := newState(root, "打开文件夹", nil, nil)
	tt := ui.NewTester(st.view, 840, 560)
	for _, tc := range []struct {
		name string
		dark bool
	}{
		{"picker-light.png", false},
		{"picker-dark.png", true},
	} {
		tt.SetDark(tc.dark)
		tt.Frame()
		f, err := os.Create(filepath.Join(outDir, tc.name))
		if err != nil {
			t.Fatal(err)
		}
		if err := png.Encode(f, tt.Image()); err != nil {
			f.Close()
			t.Fatal(err)
		}
		_ = f.Close()
	}
}
