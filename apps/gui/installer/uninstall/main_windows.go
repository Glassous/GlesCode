package main

import (
	"context"
	_ "embed"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"

	"github.com/egoist/mygo"

	"glescode/installer"
)

var version = "0.1.0"

//go:embed index.html
var pageHTML string

type Info struct {
	Version     string `json:"version"`
	InstallDir  string `json:"installDir"`
	HasUserData bool   `json:"hasUserData"`
}

type ProgressPayload struct {
	Percent  int    `json:"percent"`
	Step     string `json:"step"`
	Detail   string `json:"detail"`
	State    string `json:"state"` // running | done | error
	ErrorMsg string `json:"errorMsg"`
}

var uninstallProgress = mygo.NewEvent[ProgressPayload]("uninstall-progress")

type uninstallService struct {
	mu         sync.Mutex
	win        *mygo.Window
	dir        string
	running    bool
	deleteData bool
}

func (s *uninstallService) GetInfo() Info {
	sys := installer.DefaultSystem()
	_, dir := sys.ExistingInstall()
	if dir == "" {
		dir = s.dir
	}
	_, statErr := os.Stat(filepath.Join(sys.LocalAppData, "GlesCode"))
	return Info{Version: version, InstallDir: dir, HasUserData: statErr == nil}
}

func (s *uninstallService) StartUninstall(deleteData bool) error {
	s.mu.Lock()
	if s.running {
		s.mu.Unlock()
		return errors.New("正在卸载中，请稍候")
	}
	sys := installer.DefaultSystem()
	_, dir := sys.ExistingInstall()
	if dir == "" {
		dir = s.dir
	}
	s.running = true
	s.deleteData = deleteData
	s.dir = dir
	s.mu.Unlock()

	go func() {
		defer func() {
			s.mu.Lock()
			s.running = false
			s.mu.Unlock()
		}()
		outDir, err := installer.Uninstall(context.Background(), sys, dir, installer.UninstallOptions{DeleteUserData: deleteData}, func(p installer.Progress) {
			s.mu.Lock()
			w := s.win
			s.mu.Unlock()
			if w != nil {
				_ = uninstallProgress.Emit(w, ProgressPayload{Percent: p.Percent, Step: p.Step, Detail: p.Detail, State: "running"})
			}
		})
		s.mu.Lock()
		s.dir = outDir
		w := s.win
		s.mu.Unlock()
		if w == nil {
			return
		}
		if err != nil {
			_ = uninstallProgress.Emit(w, ProgressPayload{State: "error", ErrorMsg: err.Error()})
		} else {
			_ = uninstallProgress.Emit(w, ProgressPayload{Percent: 100, Step: "卸载完成", State: "done"})
		}
	}()
	return nil
}

func (s *uninstallService) CloseOnly() {
	mygo.App.Quit()
}

func (s *uninstallService) FinishUninstall() {
	s.mu.Lock()
	dir := s.dir
	extra := []string{}
	if s.deleteData {
		sys := installer.DefaultSystem()
		extra = append(extra, filepath.Join(sys.LocalAppData, "GlesCode"))
	}
	s.mu.Unlock()
	if dir != "" {
		installer.ScheduleSelfDelete(dir, extra...)
	}
	mygo.App.Quit()
}

func main() {
	silent, deleteData := false, false
	for _, a := range os.Args[1:] {
		switch strings.ToLower(a) {
		case "/s", "/silent":
			silent = true
		case "/deletedata":
			deleteData = true
		}
	}
	exe, _ := os.Executable()
	fallbackDir := ""
	if exe != "" {
		fallbackDir = filepath.Dir(exe)
	}
	if silent {
		if _, err := installer.Uninstall(context.Background(), installer.DefaultSystem(), fallbackDir, installer.UninstallOptions{DeleteUserData: deleteData}, nil); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		extra := []string{}
		if deleteData {
			extra = append(extra, filepath.Join(installer.DefaultSystem().LocalAppData, "GlesCode"))
		}
		if fallbackDir != "" {
			installer.ScheduleSelfDelete(fallbackDir, extra...)
		}
		os.Exit(0)
	}

	svc := &uninstallService{dir: fallbackDir}
	mygo.App.SetName("GlesCode")
	mygo.BindAs("Uninstaller", svc)
	mygo.App.WhenReady(func() {
		w := mygo.NewWindow(mygo.WindowOptions{
			Width: 600, Height: 470, MinWidth: 540, MinHeight: 430,
			Title: "卸载 GlesCode", Hidden: true,
			BackgroundColor: "light-dark(#FAF9F6, #15181E)",
		})
		svc.mu.Lock()
		svc.win = w
		svc.mu.Unlock()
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
