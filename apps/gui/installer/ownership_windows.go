package installer

import (
	"archive/zip"
	"bytes"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"golang.org/x/sys/windows"
)

func sameInstallDir(a, b string) bool {
	return a != "" && b != "" && strings.EqualFold(filepath.Clean(a), filepath.Clean(b))
}

// Reject directory junctions and other reparse points, including ancestors. Missing
// components are fine; they may be created by the installer or already removed.
func checkNoReparse(path string) error {
	for p := filepath.Clean(path); ; p = filepath.Dir(p) {
		name, err := windows.UTF16PtrFromString(p)
		if err != nil {
			return err
		}
		attrs, err := windows.GetFileAttributes(name)
		if err == nil && attrs&windows.FILE_ATTRIBUTE_REPARSE_POINT != 0 {
			return fmt.Errorf("不支持重解析点路径：%s", p)
		}
		if err != nil && !os.IsNotExist(err) {
			return err
		}
		if filepath.Dir(p) == p {
			break
		}
	}
	return nil
}

func ownedFilePath(root, rel string) (string, error) {
	clean, err := safeZipRel(rel)
	if err != nil || filepath.Clean(clean) == "." {
		return "", fmt.Errorf("无效的安装清单路径：%s", rel)
	}
	path := filepath.Join(root, filepath.Clean(clean))
	if err := checkNoReparse(path); err != nil {
		return "", err
	}
	info, err := os.Lstat(path)
	if err == nil && !info.Mode().IsRegular() {
		return "", fmt.Errorf("安装清单路径不是普通文件：%s", path)
	}
	if err != nil && !os.IsNotExist(err) {
		return "", err
	}
	return path, nil
}

func removeOwnedFile(root, rel string) error {
	path, err := ownedFilePath(root, rel)
	if err != nil {
		return err
	}
	if err := os.Remove(path); err != nil && !os.IsNotExist(err) {
		return err
	}
	// Prune only ancestors of the removed file, never unrelated directories.
	for p := filepath.Dir(path); !sameInstallDir(p, root) && filepath.Dir(p) != p; p = filepath.Dir(p) {
		if err := checkNoReparse(p); err != nil {
			break
		}
		if err := os.Remove(p); err != nil {
			break
		}
	}
	return nil
}

func validatePayloadOwnership(payload []byte, root string, old *Manifest) (replacements []string, err error) {
	owned := map[string]bool{}
	if old != nil && sameInstallDir(old.InstallDir, root) {
		for _, rel := range old.Files {
			path, err := ownedFilePath(root, rel)
			if err != nil {
				return nil, err
			}
			owned[strings.ToLower(path)] = true
		}
	}
	zr, err := zip.NewReader(bytes.NewReader(payload), int64(len(payload)))
	if err != nil {
		return nil, err
	}
	for _, f := range zr.File {
		rel, err := safeZipRel(f.Name)
		if err != nil {
			return nil, err
		}
		path := filepath.Join(root, rel)
		if err := checkNoReparse(path); err != nil {
			return nil, err
		}
		if f.FileInfo().IsDir() {
			continue
		}
		path, err = ownedFilePath(root, rel)
		if err != nil {
			return nil, err
		}
		if _, err := os.Lstat(path); err == nil {
			if !owned[strings.ToLower(path)] {
				return nil, fmt.Errorf("安装包会覆盖非 GlesCode 文件：%s", path)
			}
			replacements = append(replacements, path)
		} else if !os.IsNotExist(err) {
			return nil, err
		}
	}
	return replacements, nil
}
