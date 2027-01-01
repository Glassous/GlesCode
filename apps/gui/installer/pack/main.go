// 打包工具：将 dist 下的主程序、卸载器、运行时与许可声明打包为 payload.zip。
package main

import (
	"archive/zip"
	"compress/flate"
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"time"
)

func main() {
	app := flag.String("app", "", "GlesCode.exe 路径")
	uninst := flag.String("uninstaller", "", "Uninstall.exe 路径")
	runtimeDir := flag.String("runtime", "", "运行时目录")
	license := flag.String("license", "", "LICENSE 文件路径")
	notices := flag.String("notices", "", "notices 目录")
	out := flag.String("out", "", "输出 payload.zip 路径")
	flag.Parse()
	if *app == "" || *uninst == "" || *runtimeDir == "" || *license == "" || *notices == "" || *out == "" {
		fatal(fmt.Errorf("缺少必需参数：-app, -uninstaller, -runtime, -license, -notices, -out 均不能为空"))
	}

	start := time.Now()
	if err := os.MkdirAll(filepath.Dir(*out), 0755); err != nil {
		fatal(err)
	}
	f, err := os.Create(*out)
	if err != nil {
		fatal(err)
	}
	ok := false
	defer func() {
		if !ok {
			_ = f.Close()
			_ = os.Remove(*out)
		}
	}()
	zw := zip.NewWriter(f)
	zw.RegisterCompressor(zip.Deflate, func(w io.Writer) (io.WriteCloser, error) {
		return flate.NewWriter(w, flate.BestSpeed)
	})

	count := 0
	fail := func(err error) {
		_ = zw.Close()
		_ = f.Close()
		_ = os.Remove(*out)
		fatal(err)
	}
	addFile := func(absPath, name string) {
		info, err := os.Stat(absPath)
		if err != nil {
			fail(err)
		}
		h, err := zip.FileInfoHeader(info)
		if err != nil {
			fail(err)
		}
		h.Name = filepath.ToSlash(name)
		h.Method = zip.Deflate
		w, err := zw.CreateHeader(h)
		if err != nil {
			fail(err)
		}
		src, err := os.Open(absPath)
		if err != nil {
			fail(err)
		}
		if _, err := io.Copy(w, src); err != nil {
			src.Close()
			fail(err)
		}
		src.Close()
		count++
	}

	addFile(*app, "GlesCode.exe")
	addFile(*uninst, "Uninstall.exe")
	addFile(*license, "LICENSE")

	walkDir := func(dir, prefix string) {
		err := filepath.WalkDir(dir, func(p string, d os.DirEntry, err error) error {
			if err != nil {
				return err
			}
			if d.IsDir() {
				return nil
			}
			rel, err := filepath.Rel(dir, p)
			if err != nil {
				return err
			}
			addFile(p, filepath.Join(prefix, rel))
			if count%2000 == 0 {
				fmt.Printf("已打包 %d 个文件...\n", count)
			}
			return nil
		})
		if err != nil {
			fail(err)
		}
	}
	walkDir(*runtimeDir, "runtime")
	walkDir(*notices, "notices")

	if err := zw.Close(); err != nil {
		fail(err)
	}
	if err := f.Close(); err != nil {
		fail(err)
	}
	ok = true
	st, _ := os.Stat(*out)
	fmt.Printf("负载包已生成：%s（%d 个文件，%.1f MB，耗时 %s）\n", *out, count, float64(st.Size())/(1024*1024), time.Since(start).Round(time.Millisecond))
}

func fatal(err error) {
	fmt.Fprintln(os.Stderr, "pack 失败:", err)
	os.Exit(1)
}
