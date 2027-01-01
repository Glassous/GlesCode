//go:build windows

package folderpicker

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"syscall"
	"time"

	"golang.org/x/sys/windows"
)

type placeKind int

const (
	placeHome placeKind = iota
	placeDesktop
	placeDocuments
	placeDownloads
	placeDrive
)

type place struct {
	Label string
	Path  string
	Kind  placeKind
}

type dirEntry struct {
	Name    string
	Path    string
	ModTime time.Time
	Hidden  bool
}

func quickPlaces() []place {
	var out []place
	seen := map[string]bool{}
	add := func(label, p string, kind placeKind) {
		if p == "" {
			return
		}
		abs, err := filepath.Abs(p)
		if err != nil {
			return
		}
		st, err := os.Stat(abs)
		if err != nil || !st.IsDir() {
			return
		}
		key := strings.ToLower(filepath.Clean(abs))
		if seen[key] {
			return
		}
		seen[key] = true
		out = append(out, place{Label: label, Path: filepath.Clean(abs), Kind: kind})
	}

	if home, err := os.UserHomeDir(); err == nil {
		add("用户目录", home, placeHome)
	}
	if p, err := windows.KnownFolderPath(windows.FOLDERID_Desktop, 0); err == nil {
		add("桌面", p, placeDesktop)
	}
	if p, err := windows.KnownFolderPath(windows.FOLDERID_Documents, 0); err == nil {
		add("文档", p, placeDocuments)
	}
	if p, err := windows.KnownFolderPath(windows.FOLDERID_Downloads, 0); err == nil {
		add("下载", p, placeDownloads)
	}
	return out
}

func localDrives() []place {
	mask, err := windows.GetLogicalDrives()
	if err != nil || mask == 0 {
		return nil
	}
	var out []place
	for i := 0; i < 26; i++ {
		if mask&(1<<uint(i)) == 0 {
			continue
		}
		letter := string(rune('A' + i))
		root := letter + `:\`
		label := driveLabel(root, letter)
		out = append(out, place{Label: label, Path: root, Kind: placeDrive})
	}
	return out
}

func driveLabel(root, letter string) string {
	rootPtr, err := windows.UTF16PtrFromString(root)
	if err != nil {
		return fmt.Sprintf("本地磁盘 (%s:)", letter)
	}
	volBuf := make([]uint16, windows.MAX_PATH+1)
	err = windows.GetVolumeInformation(rootPtr, &volBuf[0], uint32(len(volBuf)), nil, nil, nil, nil, 0)
	if err == nil {
		if name := strings.TrimSpace(windows.UTF16ToString(volBuf)); name != "" {
			return fmt.Sprintf("%s (%s:)", name, letter)
		}
	}
	return fmt.Sprintf("本地磁盘 (%s:)", letter)
}

func isHiddenEntry(info os.FileInfo) bool {
	if info == nil {
		return false
	}
	if raw, ok := info.Sys().(*syscall.Win32FileAttributeData); ok {
		const hiddenOrSystem = windows.FILE_ATTRIBUTE_HIDDEN | windows.FILE_ATTRIBUTE_SYSTEM
		return raw.FileAttributes&hiddenOrSystem != 0
	}
	return false
}

func listSubDirs(dir string, showHidden bool) ([]dirEntry, error) {
	raw, err := os.ReadDir(dir)
	if err != nil {
		return nil, err
	}
	entries := make([]dirEntry, 0, len(raw))
	for _, d := range raw {
		fullPath := filepath.Join(dir, d.Name())
		isDir := d.IsDir()
		if !isDir && d.Type()&os.ModeSymlink != 0 {
			// 兼容 Windows 目录联接（Junction）与目录符号链接。
			if st, err := os.Stat(fullPath); err == nil && st.IsDir() {
				isDir = true
			}
		}
		if !isDir {
			continue
		}
		info, _ := d.Info()
		hidden := isHiddenEntry(info)
		if hidden && !showHidden {
			continue
		}
		var mod time.Time
		if info != nil {
			mod = info.ModTime()
		}
		entries = append(entries, dirEntry{
			Name:    d.Name(),
			Path:    fullPath,
			ModTime: mod,
			Hidden:  hidden,
		})
	}
	sort.Slice(entries, func(i, j int) bool {
		li := strings.ToLower(entries[i].Name)
		lj := strings.ToLower(entries[j].Name)
		if li != lj {
			return li < lj
		}
		return entries[i].Name < entries[j].Name
	})
	return entries, nil
}

// resolveInitialDir 确定选择器打开时的初始有效目录，依次尝试输入路径、其祖先目录、用户目录和盘符根目录。
func resolveInitialDir(requested string) string {
	candidates := make([]string, 0, 4)
	if s := strings.TrimSpace(requested); s != "" {
		candidates = append(candidates, expandPath(s))
	}
	if home, err := os.UserHomeDir(); err == nil && home != "" {
		candidates = append(candidates, home)
	}
	if cwd, err := os.Getwd(); err == nil && cwd != "" {
		candidates = append(candidates, cwd)
	}
	for _, c := range candidates {
		if found, ok := nearestExistingDir(c); ok {
			return found
		}
	}
	if drives := localDrives(); len(drives) > 0 {
		return drives[0].Path
	}
	return `C:\`
}

func expandPath(p string) string {
	p = strings.Trim(strings.TrimSpace(p), `"`)
	if p == "" {
		return ""
	}
	if p == "~" || strings.HasPrefix(p, "~/") || strings.HasPrefix(p, `~\`) {
		if home, err := os.UserHomeDir(); err == nil && home != "" {
			if len(p) == 1 {
				return home
			}
			return filepath.Join(home, p[2:])
		}
	}
	// 处理单独输入盘符如 "D:" 的情况，转为 "D:\"。
	if len(p) == 2 && p[1] == ':' && ((p[0] >= 'a' && p[0] <= 'z') || (p[0] >= 'A' && p[0] <= 'Z')) {
		return strings.ToUpper(p) + `\`
	}
	if abs, err := filepath.Abs(p); err == nil {
		return filepath.Clean(abs)
	}
	return filepath.Clean(p)
}

func nearestExistingDir(p string) (string, bool) {
	if p == "" {
		return "", false
	}
	abs, err := filepath.Abs(p)
	if err != nil {
		return "", false
	}
	for cur := filepath.Clean(abs); ; {
		if st, err := os.Stat(cur); err == nil && st.IsDir() {
			return cur, true
		}
		parent := filepath.Dir(cur)
		if parent == cur {
			return "", false
		}
		cur = parent
	}
}

func pathCrumbs(dir string) (labels []string, paths []string) {
	clean := filepath.Clean(dir)
	vol := filepath.VolumeName(clean)
	if vol != "" {
		root := vol + `\`
		labels = append(labels, root)
		paths = append(paths, root)
		rest := strings.TrimPrefix(clean, vol)
		rest = strings.Trim(rest, `\/`)
		if rest == "" {
			return labels, paths
		}
		cur := root
		for _, seg := range strings.Split(rest, `\`) {
			if seg == "" {
				continue
			}
			cur = filepath.Join(cur, seg)
			labels = append(labels, seg)
			paths = append(paths, cur)
		}
		return labels, paths
	}
	return []string{clean}, []string{clean}
}

func createSubDir(parent, name string) (string, error) {
	name = strings.TrimSpace(name)
	if name == "" {
		return "", errors.New("请输入文件夹名称")
	}
	if name == "." || name == ".." || strings.ContainsAny(name, `\/:*?"<>|`) || strings.TrimRight(name, ". ") != name {
		return "", errors.New("文件夹名称不能包含 \\ / : * ? \" < > |，也不能以空格或句点结尾")
	}
	target := filepath.Join(parent, name)
	if _, err := os.Stat(target); err == nil {
		return "", fmt.Errorf("已存在同名项目：%s", name)
	}
	if err := os.Mkdir(target, 0755); err != nil {
		return "", fmt.Errorf("创建文件夹失败：%w", err)
	}
	return target, nil
}
