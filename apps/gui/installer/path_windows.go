package installer

import (
	"os"
	"path/filepath"
	"strings"
	"unsafe"

	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/registry"
)

func cleanEntry(s string) string {
	s = strings.Trim(strings.TrimSpace(s), `"`)
	if s == "" {
		return ""
	}
	c := filepath.Clean(filepath.FromSlash(s))
	if len(c) > 3 {
		c = strings.TrimRight(c, `\/`)
	}
	return strings.ToLower(c)
}

func entryMatches(entry, dir string) bool {
	target := cleanEntry(dir)
	if target == "" {
		return false
	}
	if cleanEntry(entry) == target {
		return true
	}
	if strings.Contains(entry, "%") {
		return cleanEntry(os.ExpandEnv(entry)) == target
	}
	return false
}

// AddPathEntry 在分号分隔的 PATH 中追加目录（不重复），返回新字符串与是否变更。
func AddPathEntry(pathEnv, dir string) (string, bool) {
	dir = filepath.Clean(dir)
	parts := strings.Split(pathEnv, ";")
	for _, p := range parts {
		if strings.TrimSpace(p) != "" && entryMatches(p, dir) {
			return pathEnv, false
		}
	}
	out := strings.TrimRight(pathEnv, ";")
	if out != "" {
		out += ";"
	}
	return out + dir, true
}

// RemovePathEntry 移除匹配的目录条目，保留其余条目顺序与形式（含 %VAR%）。
func RemovePathEntry(pathEnv, dir string) (string, bool) {
	parts := strings.Split(pathEnv, ";")
	kept := make([]string, 0, len(parts))
	changed := false
	for _, p := range parts {
		if strings.TrimSpace(p) == "" {
			continue
		}
		if entryMatches(p, dir) {
			changed = true
			continue
		}
		kept = append(kept, p)
	}
	if !changed {
		return pathEnv, false
	}
	return strings.Join(kept, ";"), true
}

func (s *System) updateUserPath(dir string, remove bool) (bool, error) {
	k, err := s.createKey(EnvironmentRel)
	if err != nil {
		return false, err
	}
	defer k.Close()
	cur, typ, err := k.GetStringValue("Path")
	if err != nil {
		if err != registry.ErrNotExist {
			return false, err
		}
		cur, typ = "", registry.EXPAND_SZ
	}
	var next string
	var changed bool
	if remove {
		next, changed = RemovePathEntry(cur, dir)
	} else {
		next, changed = AddPathEntry(cur, dir)
	}
	if !changed {
		return false, nil
	}
	if typ == registry.SZ {
		err = k.SetStringValue("Path", next)
	} else {
		err = k.SetExpandStringValue("Path", next)
	}
	if err != nil {
		return false, err
	}
	if !s.SkipBroadcast {
		broadcastEnvironmentChange()
	}
	return true, nil
}

var procSendMessageTimeout = windows.NewLazySystemDLL("user32.dll").NewProc("SendMessageTimeoutW")

func broadcastEnvironmentChange() {
	msg, _ := windows.UTF16PtrFromString("Environment")
	var result uintptr
	// HWND_BROADCAST=0xffff, WM_SETTINGCHANGE=0x001A, SMTO_ABORTIFHUNG=0x0002
	procSendMessageTimeout.Call(0xffff, 0x001A, 0, uintptr(unsafe.Pointer(msg)), 0x0002, 5000, uintptr(unsafe.Pointer(&result)))
}
