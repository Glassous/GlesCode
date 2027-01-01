package installer

import (
	"archive/zip"
	"bytes"
	"context"
	"fmt"
	"io"
	"io/fs"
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

// extractZip 流式解压，返回写入的相对路径与本次新建文件的绝对路径。
func extractZip(ctx context.Context, data []byte, dest string, onProgress func(done, total int64, current string)) (written, created []string, total int64, err error) {
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		return nil, nil, 0, err
	}
	for _, f := range zr.File {
		if _, rerr := safeZipRel(f.Name); rerr != nil {
			return nil, nil, 0, rerr
		}
		if !f.FileInfo().IsDir() {
			total += int64(f.UncompressedSize64)
		}
	}

	var done int64
	var lastEmit time.Time
	lastPct := -1
	createdDirs := []string{}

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
			return written, created, total, err
		}
		rel, _ := safeZipRel(f.Name)
		target := filepath.Join(dest, rel)
		if f.FileInfo().IsDir() {
			if _, serr := os.Stat(target); os.IsNotExist(serr) {
				createdDirs = append(createdDirs, target)
			}
			if err := os.MkdirAll(target, 0755); err != nil {
				return written, created, total, err
			}
			continue
		}
		if err := os.MkdirAll(filepath.Dir(target), 0755); err != nil {
			return written, created, total, err
		}
		_, statErr := os.Stat(target)
		existed := statErr == nil
		src, err := f.Open()
		if err != nil {
			return written, created, total, err
		}
		n, copyErr := copyFileContents(target, src, f.Mode())
		src.Close()
		if copyErr != nil {
			return written, created, total, copyErr
		}
		done += n
		written = append(written, filepath.ToSlash(rel))
		if !existed {
			created = append(created, target)
		}
		emit(rel, false)
	}
	_ = createdDirs
	emit("完成", true)
	return written, created, total, nil
}

func copyFileContents(target string, src io.Reader, mode fs.FileMode) (int64, error) {
	perm := fs.FileMode(0644)
	if mode&0111 != 0 {
		perm = 0755
	}
	out, err := os.OpenFile(target, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, perm)
	if err != nil {
		return 0, err
	}
	n, err := io.Copy(out, src)
	cerr := out.Close()
	if err == nil {
		err = cerr
	}
	return n, err
}

func abs(v int) int {
	if v < 0 {
		return -v
	}
	return v
}
