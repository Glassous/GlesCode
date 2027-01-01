package installer

import (
	"archive/zip"
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"time"
)

func safeZipRel(name string) (string, error) {
	norm := strings.ReplaceAll(name, `\`, "/")
	if norm == "" || strings.HasPrefix(norm, "/") || strings.Contains(norm, ":") {
		return "", fmt.Errorf("不安全的压缩包路径：%s", name)
	}
	// Windows normalizes trailing dots/spaces; reject aliases and traversal
	// before comparing filenames with the install manifest.
	for _, part := range strings.Split(strings.TrimSuffix(norm, "/"), "/") {
		if part == "" || part == "." || part == ".." || strings.TrimRight(part, ". ") != part {
			return "", fmt.Errorf("不安全的压缩包路径：%s", name)
		}
	}
	rel := filepath.FromSlash(norm)
	if !filepath.IsLocal(rel) {
		return "", fmt.Errorf("压缩包路径越界：%s", name)
	}
	return rel, nil
}

func zipUncompressedSize(data []byte) (int64, error) {
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		return 0, err
	}
	var total int64
	for _, f := range zr.File {
		if _, err := safeZipRel(f.Name); err != nil {
			return 0, err
		}
		if !f.FileInfo().IsDir() {
			total += int64(f.UncompressedSize64)
		}
	}
	return total, nil
}

type fileBackup struct{ target, saved string }

// 仅记录本次创建的路径和移走的旧文件，回滚时不递归删除目录。
type payloadChanges struct {
	created, dirs []string
	backupDir     string
	backups       []fileBackup
}

func (c *payloadChanges) mkdir(dir string) error {
	info, err := os.Stat(dir)
	if err == nil && !info.IsDir() {
		return fmt.Errorf("目标不是目录：%s", dir)
	}
	if !os.IsNotExist(err) || filepath.Dir(dir) == dir {
		return err
	}
	if err := c.mkdir(filepath.Dir(dir)); err != nil {
		return err
	}
	if err := os.Mkdir(dir, 0755); err != nil {
		return err
	}
	c.dirs = append(c.dirs, dir)
	return nil
}

// 移走已登记的旧目录项，避免直接截断外部硬链接。
func (c *payloadChanges) backup(root, target string) error {
	if c.backupDir == "" {
		dir, err := os.MkdirTemp(root, ".gles-backup-")
		if err != nil {
			return err
		}
		c.backupDir = dir
	}
	saved := filepath.Join(c.backupDir, fmt.Sprint(len(c.backups)))
	if err := os.Rename(target, saved); err != nil {
		return err
	}
	c.backups = append(c.backups, fileBackup{target, saved})
	return nil
}

func (c *payloadChanges) finish(commit bool) error {
	var result error
	if !commit {
		for _, path := range c.created {
			if err := os.Remove(path); err != nil && !os.IsNotExist(err) {
				result = errors.Join(result, err)
			}
		}
	}
	for _, b := range c.backups {
		if commit {
			result = errors.Join(result, os.Remove(b.saved))
		} else {
			// 目标若已被其他程序占用，保留备份，不覆盖新文件。
			if _, err := os.Lstat(b.target); os.IsNotExist(err) {
				result = errors.Join(result, os.Rename(b.saved, b.target))
			} else {
				result = errors.Join(result, fmt.Errorf("无法恢复 %s，备份保留在 %s", b.target, b.saved))
			}
		}
	}
	if c.backupDir != "" {
		result = errors.Join(result, os.Remove(c.backupDir))
	}
	if !commit {
		for i := len(c.dirs) - 1; i >= 0; i-- {
			result = errors.Join(result, os.Remove(c.dirs[i]))
		}
	}
	return result
}

func (c *payloadChanges) extractZip(ctx context.Context, data []byte, dest string, onProgress func(done, total int64, current string)) (written []string, err error) {
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		return nil, err
	}
	var total int64
	for _, f := range zr.File {
		if _, rerr := safeZipRel(f.Name); rerr != nil {
			return nil, rerr
		}
		if !f.FileInfo().IsDir() {
			total += int64(f.UncompressedSize64)
		}
	}

	var done int64
	var lastEmit time.Time
	lastPct := -1

	emit := func(cur string, force bool) {
		pct := 100
		if total > 0 {
			pct = int(done * 100 / total)
		}
		if !force && time.Since(lastEmit) < 100*time.Millisecond && abs(pct-lastPct) < 1 {
			return
		}
		lastEmit, lastPct = time.Now(), pct
		if onProgress != nil {
			onProgress(done, total, cur)
		}
	}

	for _, f := range zr.File {
		if err := ctx.Err(); err != nil {
			return written, err
		}
		rel, _ := safeZipRel(f.Name)
		target := filepath.Join(dest, rel)
		if f.FileInfo().IsDir() {
			if err := c.mkdir(target); err != nil {
				return nil, err
			}
			continue
		}
		if err := c.mkdir(filepath.Dir(target)); err != nil {
			return nil, err
		}
		src, err := f.Open()
		if err != nil {
			return nil, err
		}
		out, err := os.OpenFile(target, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0644)
		if err != nil {
			src.Close()
			return nil, err
		}
		c.created = append(c.created, target)
		n, copyErr := io.Copy(out, src)
		if err := errors.Join(copyErr, out.Close(), src.Close()); err != nil {
			return nil, err
		}
		done += n
		written = append(written, filepath.ToSlash(rel))
		emit(rel, false)
	}

	emit("完成", true)
	return written, nil
}

func abs(v int) int {
	if v < 0 {
		return -v
	}
	return v
}
