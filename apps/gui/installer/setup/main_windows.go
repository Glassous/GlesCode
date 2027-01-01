package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"syscall"

	"github.com/egoist/mygo"
	"golang.org/x/sys/windows"

	"glescode/folderpicker"
	"glescode/installer"
)

var version = "0.1.0"

type Defaults struct {
	Version          string            `json:"version"`
	Dir              string            `json:"dir"`
	Installed        bool              `json:"installed"`
	Options          installer.Options `json:"options"`
	PayloadAvailable bool              `json:"payloadAvailable"`
	NeededBytes      int64             `json:"neededBytes"`
	FreeBytes        uint64            `json:"freeBytes"`
}

type DiskInfo struct {
	FreeBytes   uint64 `json:"freeBytes"`
	NeededBytes int64  `json:"neededBytes"`
}

type ProgressPayload struct {
	Percent  int    `json:"percent"`
	Step     string `json:"step"`
	Detail   string `json:"detail"`
	State    string `json:"state"` // running | done | error | cancelled
	ErrorMsg string `json:"errorMsg"`
}

var progressEvent = mygo.NewEvent[ProgressPayload]("install-progress")

type setupService struct {
	mu        sync.Mutex
	win       *mygo.Window
	running   bool
	cancel    context.CancelFunc
	targetDir string
}

func defaultOptions(dir string) installer.Options {
	return installer.Options{
		Dir: dir, AddToPath: true, ContextMenu: true, FileAssoc: true, DesktopShortcut: true,
	}
}

func (s *setupService) GetDefaults() Defaults {
	sys := installer.DefaultSystem()
	dir := installer.DefaultInstallDir()
	opts := defaultOptions(dir)
	installed := false
	needed := int64(0)
	if n, err := installer.PayloadUncompressedSize(payloadZip); err == nil {
		needed = n
	}
	if m, oldDir := sys.ExistingInstall(); oldDir != "" {
		dir = oldDir
		opts.Dir = oldDir
		installed = m != nil
		if m != nil {
			opts = m.Options
			opts.Dir = dir
		}
	}
	free, _ := installer.DiskFreeBytes(dir)
	return Defaults{
		Version: version, Dir: dir, Installed: installed, Options: opts,
		PayloadAvailable: len(payloadZip) > 0, NeededBytes: needed, FreeBytes: free,
	}
}

func (s *setupService) BrowseDir(ctx context.Context, current string) (string, error) {
	return folderpicker.Pick(folderpicker.Options{
		Parent:       mygo.CallerWindow(ctx),
		Title:        "GlesCode · 选择安装位置",
		DefaultPath:  current,
		ConfirmLabel: "选择此目录",
		Icon:         installer.IconPNG(),
	})
}

func (s *setupService) ValidateDir(dir string) string {
	if err := installer.ValidateInstallDir(dir); err != nil {
		return err.Error()
	}
	return ""
}

func (s *setupService) DiskInfo(dir string) DiskInfo {
	free, _ := installer.DiskFreeBytes(dir)
	needed, _ := installer.PayloadUncompressedSize(payloadZip)
	return DiskInfo{FreeBytes: free, NeededBytes: needed}
}

func (s *setupService) IsRunning(dir string) bool {
	return installer.HasRunningProcesses(dir)
}

func (s *setupService) StartInstall(opts installer.Options, closeRunning bool) error {
	s.mu.Lock()
	if s.running {
		s.mu.Unlock()
		return errors.New("安装正在进行中")
	}
	if len(payloadZip) == 0 {
		s.mu.Unlock()
		return errors.New("当前为开发构建，未嵌入安装负载包")
	}
	if err := installer.ValidateInstallDir(opts.Dir); err != nil {
		s.mu.Unlock()
		return err
	}
	absDir, _ := filepath.Abs(opts.Dir)
	opts.Dir = absDir
	ctx, cancel := context.WithCancel(context.Background())
	s.running = true
	s.cancel = cancel
	s.targetDir = absDir
	s.mu.Unlock()

	go func() {
		defer func() {
			s.mu.Lock()
			s.running = false
			s.cancel = nil
			s.mu.Unlock()
			cancel()
		}()
		emit := func(p ProgressPayload) {
			s.mu.Lock()
			w := s.win
			s.mu.Unlock()
			if w != nil {
				_ = progressEvent.Emit(w, p)
			}
		}
		m, err := installer.Install(ctx, installer.DefaultSystem(), opts, version, payloadZip, closeRunning, func(p installer.Progress) {
			emit(ProgressPayload{Percent: p.Percent, Step: p.Step, Detail: p.Detail, State: "running"})
		})
		if err != nil {
			state := "error"
			if errors.Is(err, context.Canceled) || strings.Contains(err.Error(), "已取消") {
				state = "cancelled"
			}
			emit(ProgressPayload{Percent: 0, Step: "未完成", State: state, ErrorMsg: err.Error()})
			return
		}
		emit(ProgressPayload{Percent: 100, Step: "安装完成", Detail: m.InstallDir, State: "done"})
	}()
	return nil
}

func (s *setupService) CancelInstall() {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.cancel != nil {
		s.cancel()
	}
}

func (s *setupService) CloseInstaller(launch bool) {
	s.mu.Lock()
	dir := s.targetDir
	running := s.running
	s.mu.Unlock()
	if running {
		return
	}
	if launch && dir != "" {
		cmd := exec.Command(filepath.Join(dir, "GlesCode.exe"))
		cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true, CreationFlags: windows.CREATE_NEW_PROCESS_GROUP}
		if cmd.Start() == nil {
			_ = cmd.Process.Release()
		}
	}
	mygo.App.Quit()
}

func parseArgs(args []string) (silent bool, dir string) {
	for _, a := range args {
		la := strings.ToLower(a)
		if la == "/s" || la == "/silent" {
			silent = true
		} else if strings.HasPrefix(la, "/d=") || strings.HasPrefix(la, "-d=") {
			dir = strings.Trim(strings.TrimSpace(a[3:]), `"`)
		}
	}
	return
}

func resolveSilentOptions(sys *installer.System, dirArg string) installer.Options {
	m, oldDir := sys.ExistingInstall()
	dir := dirArg
	if dir == "" {
		if oldDir != "" {
			dir = oldDir
		} else {
			dir = installer.DefaultInstallDir()
		}
	}
	opts := defaultOptions(dir)
	if m != nil {
		keep := m.Options
		keep.Dir = dir
		opts = keep
	}
	return opts
}

func main() {
	silent, dirArg := parseArgs(os.Args[1:])
	if silent {
		sys := installer.DefaultSystem()
		opts := resolveSilentOptions(sys, dirArg)
		if _, err := installer.Install(context.Background(), sys, opts, version, payloadZip, true, nil); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		os.Exit(0)
	}

	svc := &setupService{}
	mygo.App.SetName("GlesCode")
	mygo.BindAs("Setup", svc)
	mygo.App.WhenReady(func() {
		w := mygo.NewWindow(mygo.WindowOptions{
			Width: 900, Height: 620, MinWidth: 820, MinHeight: 560,
			Title: "GlesCode 安装向导", Hidden: true,
			BackgroundColor: "light-dark(#FAF9F6, #15181E)",
		})
		svc.win = w
		_ = w.SetIcon(installer.IconPNG())
		w.OnReadyToShow(func() { w.Show() })
		w.OnClose(func(e *mygo.CloseEvent) {
			svc.mu.Lock()
			busy := svc.running
			svc.mu.Unlock()
			if busy {
				e.PreventDefault()
			}
		})
		w.Page().LoadHTML(pageHTML, "")
	})
	if err := mygo.App.Run(); err != nil {
		fmt.Fprintln(os.Stderr, err)
	}
}
