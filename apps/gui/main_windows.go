package main

import (
	"bufio"
	"crypto/rand"
	_ "embed"
	"fmt"
	"io"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"syscall"
	"time"
	"unsafe"

	"github.com/egoist/mygo"
	"golang.org/x/sys/windows"
)

//go:embed icon.png
var windowIcon []byte

// Only integration-test builds capture the disposable fixture window.
var smoke string

func main() {
	mygo.App.SetName("GlesCode")
	var job windows.Handle
	mygo.App.WhenReady(func() {
		folder := ""
		if len(os.Args) == 2 {
			folder = os.Args[1]
		} else if len(os.Args) == 1 {
			paths, err := mygo.Dialog.Open(mygo.OpenDialogOptions{Directory: true, Title: "GlesCode · 打开项目文件夹"})
			if err != nil {
				fail(err)
				return
			}
			if len(paths) == 0 {
				mygo.App.Quit()
				return
			}
			folder = paths[0]
		}
		stat, err := os.Stat(folder)
		if err != nil || !stat.IsDir() {
			fail(fmt.Errorf("请选择一个有效的项目文件夹"))
			return
		}
		folder, _ = filepath.Abs(folder)
		address, handle, err := start(folder)
		if err != nil {
			fail(err)
			return
		}
		job = handle
		w := mygo.NewWindow(mygo.WindowOptions{Width: 1280, Height: 820, Title: filepath.Base(folder) + " — GlesCode", URL: address, Page: mygo.PageOptions{Untrusted: true}})
		_ = w.SetIcon(windowIcon)
		origin, _ := url.Parse(address)
		w.Page().OnWillNavigate(func(e *mygo.NavigateEvent) {
			u, err := url.Parse(e.URL)
			if err != nil || u.Scheme != origin.Scheme || u.Host != origin.Host {
				e.PreventDefault()
			}
		})
		if smoke == "yes" {
			w.Page().OnDidFailLoad(func(e *mygo.LoadError) { fmt.Println(e.Description, e.Code) })
			w.Page().OnDidNavigate(func(s string) { fmt.Println("navigated") })
		}
		if smoke == "yes" {
			go func() {
				time.Sleep(11 * time.Second)
				if b, e := w.CapturePage(); e == nil {
					os.WriteFile(".cache/window.png", b, 0600)
				}
				mygo.App.Quit()
			}()
		}
	})
	err := mygo.App.Run()
	if job != 0 {
		windows.CloseHandle(job)
	}
	if err != nil {
		alert(err)
	}
}

func alert(err error) {
	windows.MessageBox(0, windows.StringToUTF16Ptr(err.Error()), windows.StringToUTF16Ptr("GlesCode"), windows.MB_ICONERROR)
}
func fail(err error) { alert(err); mygo.App.Quit() }

var listenRE = regexp.MustCompile(`Extension host agent listening on ([0-9]+)`)

func start(folder string) (string, windows.Handle, error) {
	exe, err := os.Executable()
	if err != nil {
		return "", 0, err
	}
	root := filepath.Join(filepath.Dir(exe), "runtime")
	data := filepath.Join(os.Getenv("LOCALAPPDATA"), "GlesCode", "server")
	if smoke == "yes" {
		data, _ = filepath.Abs(".cache/smoke")
	}
	if err = os.MkdirAll(data, 0700); err != nil {
		return "", 0, err
	}
	job, err := windows.CreateJobObject(nil, nil)
	if err != nil {
		return "", 0, err
	}
	ok := false
	defer func() {
		if !ok {
			windows.CloseHandle(job)
		}
	}()
	var info windows.JOBOBJECT_EXTENDED_LIMIT_INFORMATION
	info.BasicLimitInformation.LimitFlags = windows.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
	if _, err = windows.SetInformationJobObject(job, windows.JobObjectExtendedLimitInformation, uintptr(unsafe.Pointer(&info)), uint32(unsafe.Sizeof(info))); err != nil {
		return "", 0, err
	}
	token := rand.Text()
	cmd := exec.Command(filepath.Join(root, "node.exe"), "out/server-main.js", "--host", "127.0.0.1", "--port", "0", "--connection-token", token, "--server-data-dir", data, "--telemetry-level", "off")
	cmd.Dir = root
	cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true, CreationFlags: windows.CREATE_NO_WINDOW}
	out, err := cmd.StdoutPipe()
	if err != nil {
		return "", 0, err
	}
	cmd.Stderr = cmd.Stdout
	if err = cmd.Start(); err != nil {
		return "", 0, err
	}
	h, err := windows.OpenProcess(windows.PROCESS_SET_QUOTA|windows.PROCESS_TERMINATE, false, uint32(cmd.Process.Pid))
	if err == nil {
		err = windows.AssignProcessToJobObject(job, h)
		windows.CloseHandle(h)
	}
	if err != nil {
		cmd.Process.Kill()
		cmd.Wait()
		return "", 0, err
	}
	ready := make(chan string, 1)
	go func() {
		defer cmd.Wait()
		s := bufio.NewScanner(out)
		for s.Scan() {
			if m := listenRE.FindStringSubmatch(s.Text()); m != nil {
				ready <- m[1]
				io.Copy(io.Discard, out)
				return
			}
		}
		ready <- ""
	}()
	select {
	case port := <-ready:
		if port == "" {
			return "", 0, fmt.Errorf("Code OSS 服务启动失败，请检查安装文件")
		}
		ok = true
		return "http://127.0.0.1:" + port + "/?tkn=" + token + "&folder=" + url.QueryEscape("/"+filepath.ToSlash(folder)), job, nil
	case <-time.After(25 * time.Second):
		return "", 0, fmt.Errorf("Code OSS 服务启动超时")
	}
}
