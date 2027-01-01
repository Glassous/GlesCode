package main

import (
	"bufio"
	"context"
	"crypto/rand"
	"fmt"
	"io"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"syscall"
	"time"
	"unsafe"

	"github.com/egoist/mygo"
	"golang.org/x/sys/windows"

	"glescode/folderpicker"
	"glescode/installer"
)

// Only integration-test builds capture the disposable fixture window.
var smoke string

// appVersion 由构建脚本通过 -ldflags -X 注入。
var appVersion = "0.1.0"

func windowTitle(folder string) string {
	if folder == "" {
		return "GlesCode"
	}
	clean := filepath.Clean(folder)
	base := filepath.Base(clean)
	if base == "" || base == "." || base == string(filepath.Separator) {
		return clean + " — GlesCode"
	}
	return base + " — GlesCode"
}

type glesService struct {
	mu     sync.Mutex
	origin string
	token  string
	folder string
}

func (s *glesService) OpenFolder(ctx context.Context) error {
	w := mygo.CallerWindow(ctx)
	p := mygo.CallerPage(ctx)
	s.mu.Lock()
	origin, token, cur := s.origin, s.token, s.folder
	s.mu.Unlock()
	if w == nil || p == nil || origin == "" {
		return nil
	}
	chosen, err := folderpicker.Pick(folderpicker.Options{
		Parent:       w,
		Title:        "GlesCode · 打开项目文件夹",
		DefaultPath:  cur,
		ConfirmLabel: "打开文件夹",
		Icon:         installer.IconPNG(),
	})
	if err != nil || chosen == "" {
		return err
	}
	folder, err := filepath.Abs(chosen)
	if err != nil {
		return err
	}
	s.mu.Lock()
	s.folder = folder
	s.mu.Unlock()
	w.SetTitle(windowTitle(folder))
	target := origin + "/?tkn=" + token + "&folder=" + url.QueryEscape("/"+filepath.ToSlash(folder))
	return p.LoadURL(target)
}

func (s *glesService) OpenFile(ctx context.Context) error {
	w := mygo.CallerWindow(ctx)
	p := mygo.CallerPage(ctx)
	s.mu.Lock()
	origin, token := s.origin, s.token
	s.mu.Unlock()
	if w == nil || p == nil || origin == "" {
		return nil
	}
	paths, err := mygo.Dialog.Open(mygo.OpenDialogOptions{
		Parent: w,
		Title:  "GlesCode · 打开文件",
	})
	if err != nil || len(paths) == 0 {
		return err
	}
	filePath, err := filepath.Abs(paths[0])
	if err != nil {
		return err
	}
	folder := filepath.Dir(filePath)
	s.mu.Lock()
	s.folder = folder
	s.mu.Unlock()
	w.SetTitle(windowTitle(folder))
	target := origin + "/?tkn=" + token + "&folder=" + url.QueryEscape("/"+filepath.ToSlash(folder)) + "&glesopen=" + url.QueryEscape(filepath.ToSlash(filePath))
	return p.LoadURL(target)
}

func main() {
	_ = appVersion
	mygo.App.SetName("GlesCode")
	svc := &glesService{}
	mygo.BindAs("Gles", svc)
	var job windows.Handle
	mygo.App.WhenReady(func() {
		arg := ""
		for _, a := range os.Args[1:] {
			if !strings.HasPrefix(a, "--") {
				arg = a
				break
			}
		}
		folder := ""
		openFile := ""
		if arg != "" {
			abs, err := filepath.Abs(arg)
			if err != nil {
				fail(err)
				return
			}
			stat, err := os.Stat(abs)
			if err != nil || (!stat.IsDir() && !stat.Mode().IsRegular()) {
				fail(fmt.Errorf("请选择一个有效的项目文件夹或文件"))
				return
			}
			if stat.IsDir() {
				folder = abs
			} else {
				folder = filepath.Dir(abs)
				openFile = filepath.ToSlash(abs)
			}
			folder, _ = filepath.Abs(folder)
		}
		address, token, handle, err := start(folder, openFile)
		if err != nil {
			fail(err)
			return
		}
		job = handle
		origin, _ := url.Parse(address)
		svc.mu.Lock()
		svc.origin = origin.Scheme + "://" + origin.Host
		svc.token = token
		svc.folder = folder
		svc.mu.Unlock()
		title := windowTitle(folder)
		w := mygo.NewWindow(mygo.WindowOptions{
			Width: 1280, Height: 820, MinWidth: 960, MinHeight: 600,
			Title:           title,
			TitleBarStyle:   mygo.TitleBarHidden,
			TitleBarHeight:  35,
			BackgroundColor: "light-dark(#F0EFEA, #1D2129)",
			StateKey:        "main",
			URL:             address,
			Page:            mygo.PageOptions{TrustedOrigins: []string{origin.Scheme + "://" + origin.Host}},
		})
		_ = w.SetIcon(installer.IconPNG())
		w.SetWindowButtonsTheme(mygo.ThemeSystem)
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

func start(folder, openFile string) (string, string, windows.Handle, error) {
	exe, err := os.Executable()
	if err != nil {
		return "", "", 0, err
	}
	root := filepath.Join(filepath.Dir(exe), "runtime")
	localAppData := os.Getenv("LOCALAPPDATA")
	if localAppData == "" {
		if home := os.Getenv("USERPROFILE"); home != "" {
			localAppData = filepath.Join(home, "AppData", "Local")
		}
	}
	data := filepath.Join(localAppData, "GlesCode", "server")
	if smoke == "yes" {
		data, _ = filepath.Abs(".cache/smoke")
	}
	if err = os.MkdirAll(data, 0700); err != nil {
		return "", "", 0, err
	}
	job, err := windows.CreateJobObject(nil, nil)
	if err != nil {
		return "", "", 0, err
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
		return "", "", 0, err
	}
	token := rand.Text()
	cmd := exec.Command(filepath.Join(root, "node.exe"), "out/server-main.js", "--host", "127.0.0.1", "--port", "0", "--connection-token", token, "--server-data-dir", data, "--telemetry-level", "off")
	cmd.Dir = root
	cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true, CreationFlags: windows.CREATE_NO_WINDOW}
	out, err := cmd.StdoutPipe()
	if err != nil {
		return "", "", 0, err
	}
	cmd.Stderr = cmd.Stdout
	if err = cmd.Start(); err != nil {
		return "", "", 0, err
	}
	h, err := windows.OpenProcess(windows.PROCESS_SET_QUOTA|windows.PROCESS_TERMINATE, false, uint32(cmd.Process.Pid))
	if err == nil {
		err = windows.AssignProcessToJobObject(job, h)
		windows.CloseHandle(h)
	}
	if err != nil {
		cmd.Process.Kill()
		cmd.Wait()
		return "", "", 0, err
	}
	type startResult struct {
		port string
		tail string
	}
	ready := make(chan startResult, 1)
	go func() {
		defer cmd.Wait()
		s := bufio.NewScanner(out)
		s.Buffer(make([]byte, 0, 64*1024), 1024*1024)
		var lines []string
		for s.Scan() {
			line := s.Text()
			if m := listenRE.FindStringSubmatch(line); m != nil {
				ready <- startResult{port: m[1]}
				io.Copy(io.Discard, out)
				return
			}
			trimmed := strings.TrimSpace(line)
			lower := strings.ToLower(trimmed)
			if trimmed != "" && !strings.Contains(lower, "tkn=") && !strings.Contains(lower, "token") {
				if len(lines) >= 5 {
					lines = lines[1:]
				}
				lines = append(lines, trimmed)
			}
		}
		ready <- startResult{tail: strings.Join(lines, "\n")}
	}()
	select {
	case res := <-ready:
		if res.port == "" {
			if res.tail != "" {
				return "", "", 0, fmt.Errorf("Code OSS 服务启动失败，请检查安装文件\n\n%s", res.tail)
			}
			return "", "", 0, fmt.Errorf("Code OSS 服务启动失败，请检查安装文件")
		}
		ok = true
		u := "http://127.0.0.1:" + res.port + "/?tkn=" + token
		if folder != "" {
			u += "&folder=" + url.QueryEscape("/"+filepath.ToSlash(folder))
		}
		if openFile != "" {
			u += "&glesopen=" + url.QueryEscape(openFile)
		}
		return u, token, job, nil
	case <-time.After(25 * time.Second):
		return "", "", 0, fmt.Errorf("Code OSS 服务启动超时")
	}
}
