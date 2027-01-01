//go:build windows

// Package folderpicker 提供基于 MyGo 原生 GPU 渲染 (mygo/ui) 的图形化文件夹选择器，
// 不依赖 WebView2 或系统默认 IFileOpenDialog，风格与 GlesCode 深浅主题保持一致。
package folderpicker

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"

	"github.com/egoist/mygo"
	"github.com/egoist/mygo/ui"
)

// Options 配置纯 MyGo 原生文件夹选择器窗口。
type Options struct {
	Parent       *mygo.Window
	Title        string
	DefaultPath  string
	ConfirmLabel string
	Icon         []byte
}

// Pick 以模态子窗口形式打开纯 MyGo 原生图形化文件夹选择器，阻塞等待用户选择或取消。
// 用户取消或关闭窗口时返回 ("", nil)。
func Pick(opts Options) (string, error) {
	title := strings.TrimSpace(opts.Title)
	if title == "" {
		title = "GlesCode · 选择文件夹"
	}
	confirmLabel := strings.TrimSpace(opts.ConfirmLabel)
	if confirmLabel == "" {
		confirmLabel = "选择文件夹"
	}

	resultCh := make(chan string, 1)
	var finishOnce sync.Once
	var winMu sync.Mutex
	var win *mygo.Window

	deliver := func(chosen string) {
		finishOnce.Do(func() {
			resultCh <- chosen
		})
	}
	closeWin := func() {
		winMu.Lock()
		w := win
		winMu.Unlock()
		if w != nil {
			w.Close()
		}
	}

	st := newState(opts.DefaultPath, confirmLabel, func(chosen string) {
		deliver(chosen)
		closeWin()
	}, func() {
		deliver("")
		closeWin()
	})

	w := mygo.NewWindow(mygo.WindowOptions{
		Parent:          opts.Parent,
		Modal:           opts.Parent != nil,
		Title:           title,
		Width:           840,
		Height:          560,
		MinWidth:        680,
		MinHeight:       440,
		BackgroundColor: "light-dark(#FAF9F6, #15181E)",
		Content:         ui.View(st.view),
	})
	winMu.Lock()
	win = w
	winMu.Unlock()

	if len(opts.Icon) > 0 {
		_ = w.SetIcon(opts.Icon)
	}
	w.SetWindowButtonsTheme(mygo.ThemeSystem)
	w.OnClosed(func() {
		deliver("")
	})

	return <-resultCh, nil
}

type pickerState struct {
	confirmLabel string
	onConfirm    func(string)
	onCancel     func()

	places []place
	drives []place

	currentDir string
	pathInput  string
	pathErr    string
	search     string
	showHidden bool

	allEntries []dirEntry
	filtered   []dirEntry
	readErr    string

	history []string
	histIdx int

	selectedRow int
	listState   ui.ListState
	crumbIdx    int

	newFolderOpen bool
	newFolderName string
	newFolderErr  string
	newFolderKey  int
}

func newState(defaultPath, confirmLabel string, onConfirm func(string), onCancel func()) *pickerState {
	if confirmLabel == "" {
		confirmLabel = "选择文件夹"
	}
	s := &pickerState{
		confirmLabel: confirmLabel,
		onConfirm:    onConfirm,
		onCancel:     onCancel,
		places:       quickPlaces(),
		drives:       localDrives(),
		selectedRow:  -1,
		histIdx:      -1,
	}
	initial := resolveInitialDir(defaultPath)
	s.navigate(initial, true)
	return s
}

func (s *pickerState) navigate(dir string, recordHistory bool) {
	clean := filepath.Clean(dir)
	st, err := os.Stat(clean)
	if err != nil || !st.IsDir() {
		s.pathErr = fmt.Sprintf("目录不存在或无法访问：%s", clean)
		return
	}
	s.currentDir = clean
	s.pathInput = clean
	s.pathErr = ""
	s.search = ""
	if recordHistory {
		if s.histIdx < 0 || !strings.EqualFold(s.history[s.histIdx], clean) {
			s.history = append(s.history[:s.histIdx+1], clean)
			s.histIdx = len(s.history) - 1
		}
	}
	s.reload()
}

func (s *pickerState) reload() {
	entries, err := listSubDirs(s.currentDir, s.showHidden)
	if err != nil {
		s.allEntries = nil
		s.filtered = nil
		s.readErr = fmt.Sprintf("无法读取目录内容：%v", err)
		s.selectedRow = -1
		s.listState = ui.ListState{}
		return
	}
	s.readErr = ""
	s.allEntries = entries
	s.applyFilter(true)
}

func (s *pickerState) applyFilter(resetList bool) {
	q := strings.ToLower(strings.TrimSpace(s.search))
	if q == "" {
		s.filtered = s.allEntries
	} else {
		out := make([]dirEntry, 0, len(s.allEntries))
		for _, e := range s.allEntries {
			if strings.Contains(strings.ToLower(e.Name), q) {
				out = append(out, e)
			}
		}
		s.filtered = out
	}
	if resetList {
		s.selectedRow = -1
		s.listState = ui.ListState{}
	} else if s.selectedRow >= len(s.filtered) {
		s.selectedRow = -1
	}
}

func (s *pickerState) canGoBack() bool    { return s.histIdx > 0 }
func (s *pickerState) canGoForward() bool { return s.histIdx >= 0 && s.histIdx < len(s.history)-1 }
func (s *pickerState) canGoUp() bool      { return filepath.Dir(s.currentDir) != s.currentDir }

func (s *pickerState) goBack() {
	if !s.canGoBack() {
		return
	}
	s.histIdx--
	s.navigate(s.history[s.histIdx], false)
}

func (s *pickerState) goForward() {
	if !s.canGoForward() {
		return
	}
	s.histIdx++
	s.navigate(s.history[s.histIdx], false)
}

func (s *pickerState) goUp() {
	if !s.canGoUp() {
		return
	}
	s.navigate(filepath.Dir(s.currentDir), true)
}

// targetDir 返回当前点击“选择文件夹”按钮将会选中的最终路径：
// 若用户在列表中单击选中了某个子目录，则优先选用该子目录；否则选用当前所在目录。
func (s *pickerState) targetDir() string {
	if s.selectedRow >= 0 && s.selectedRow < len(s.filtered) {
		return s.filtered[s.selectedRow].Path
	}
	return s.currentDir
}

func (s *pickerState) confirm() {
	if s.onConfirm != nil {
		s.onConfirm(s.targetDir())
	}
}

func (s *pickerState) cancel() {
	if s.onCancel != nil {
		s.onCancel()
	}
}

func (s *pickerState) submitPathInput() {
	raw := expandPath(s.pathInput)
	if raw == "" {
		s.pathErr = "请输入有效的绝对路径"
		return
	}
	if !filepath.IsAbs(raw) {
		s.pathErr = "请输入完整的绝对路径（例如 D:\\Projects）"
		return
	}
	s.navigate(raw, true)
}

func (s *pickerState) submitNewFolder() {
	created, err := createSubDir(s.currentDir, s.newFolderName)
	if err != nil {
		s.newFolderErr = err.Error()
		return
	}
	s.newFolderOpen = false
	s.newFolderName = ""
	s.newFolderErr = ""
	s.newFolderKey++
	s.reload()
	for i, e := range s.filtered {
		if strings.EqualFold(e.Path, created) {
			s.selectedRow = i
			break
		}
	}
}

func glesTheme(dark bool) *ui.Theme {
	if dark {
		t := ui.DarkTheme()
		t.Background = ui.Hex("#15181E")
		t.Surface = ui.Hex("#1D2129")
		t.SurfaceHover = ui.Hex("#262C36")
		t.SurfacePressed = ui.Hex("#2F3643")
		t.Border = ui.Hex("#303743")
		t.Text = ui.Hex("#DFE6ED")
		t.TextMuted = ui.Hex("#98A4B3")
		t.Accent = ui.Hex("#71DFCD")
		t.AccentHover = ui.Hex("#5CCBB9")
		t.AccentPressed = ui.Hex("#49B6A4")
		t.AccentText = ui.Hex("#15181E")
		t.Danger = ui.Hex("#F07167")
		t.Selection = ui.RGBA(113, 223, 205, 0.22)
		t.Focus = ui.RGBA(113, 223, 205, 0.55)
		t.Radius = 6
		t.FontSize = 13.5
		return t
	}
	t := ui.LightTheme()
	t.Background = ui.Hex("#FAF9F6")
	t.Surface = ui.Hex("#F0EFEA")
	t.SurfaceHover = ui.Hex("#E6E4DD")
	t.SurfacePressed = ui.Hex("#DCDAD2")
	t.Border = ui.Hex("#DDDCD8")
	t.Text = ui.Hex("#233043")
	t.TextMuted = ui.Hex("#647080")
	t.Accent = ui.Hex("#1758A8")
	t.AccentHover = ui.Hex("#134B90")
	t.AccentPressed = ui.Hex("#0F3D77")
	t.AccentText = ui.Hex("#FAF9F6")
	t.Danger = ui.Hex("#C4362B")
	t.Selection = ui.RGBA(23, 88, 168, 0.16)
	t.Focus = ui.RGBA(23, 88, 168, 0.45)
	t.Radius = 6
	t.FontSize = 13.5
	return t
}

func (s *pickerState) view(c *ui.Context) {
	t := glesTheme(c.Theme().Dark)
	c.SetTheme(t)

	// 全局快捷键（新建文件夹弹窗打开时不抢占按键）。
	if !s.newFolderOpen {
		if c.Shortcut(0, ui.KeyEscape) {
			s.cancel()
		}
		if c.Shortcut(ui.Alt, ui.KeyLeft) {
			s.goBack()
		}
		if c.Shortcut(ui.Alt, ui.KeyRight) {
			s.goForward()
		}
		if c.Shortcut(ui.Alt, ui.KeyUp) {
			s.goUp()
		}
		if c.Shortcut(0, ui.KeyF5) {
			s.reload()
		}
	}

	ui.Column(c).Fill().Background(t.Background).Children(func() {
		s.topToolbar(c, t)
		ui.Divider(c)
		s.subToolbar(c, t)
		ui.Divider(c)

		ui.Row(c).Grow(1).Clip().Children(func() {
			s.sidebar(c, t)
			ui.Divider(c)
			s.folderPane(c, t)
		})

		ui.Divider(c)
		s.footerBar(c, t)
	})

	s.newFolderModal(c, t)
}

func (s *pickerState) topToolbar(c *ui.Context, t *ui.Theme) {
	ui.Column(c).Background(t.Surface).Padding(10, 14).Gap(6).Children(func() {
		ui.Row(c).Gap(6).AlignItems(ui.Center).Children(func() {
			if ui.Button(c, "").Label("返回").Tooltip("返回 (Alt+Left)").Disabled(!s.canGoBack()).Padding(6, 8).Children(func() {
				ui.Icon(c, icoBack)
			}).Clicked() {
				s.goBack()
			}
			if ui.Button(c, "").Label("前进").Tooltip("前进 (Alt+Right)").Disabled(!s.canGoForward()).Padding(6, 8).Children(func() {
				ui.Icon(c, icoForward)
			}).Clicked() {
				s.goForward()
			}
			if ui.Button(c, "").Label("上一级").Tooltip("上一级目录 (Alt+Up)").Disabled(!s.canGoUp()).Padding(6, 8).Children(func() {
				ui.Icon(c, icoUp)
			}).Clicked() {
				s.goUp()
			}
			if ui.Button(c, "").Label("刷新").Tooltip("刷新列表 (F5)").Padding(6, 8).Children(func() {
				ui.Icon(c, icoRefresh)
			}).Clicked() {
				s.reload()
			}

			pathIn := ui.TextInput(c, &s.pathInput).
				Label("路径栏").
				Placeholder("输入绝对路径并按 Enter 跳转").
				Grow(1)
			if pathIn.Changed() {
				s.pathErr = ""
			}
			if pathIn.Submitted() {
				s.submitPathInput()
			}

			if ui.Button(c, "").Label("新建文件夹").Tooltip("在当前目录下新建文件夹").Padding(6, 10).Gap(6).Children(func() {
				ui.Icon(c, icoNewFolder)
				ui.Text(c, "新建文件夹").SingleLine()
			}).Clicked() {
				s.newFolderOpen = true
				s.newFolderName = ""
				s.newFolderErr = ""
				s.newFolderKey++
			}
		})
		if s.pathErr != "" {
			ui.Text(c, s.pathErr).TextColor(t.Danger).FontSize(12).SingleLine()
		}
	})
}

func (s *pickerState) subToolbar(c *ui.Context, t *ui.Theme) {
	labels, paths := pathCrumbs(s.currentDir)
	if n := len(labels); n > 4 {
		labels = []string{labels[0], "…", labels[n-3], labels[n-2], labels[n-1]}
		paths = []string{paths[0], paths[n-4], paths[n-3], paths[n-2], paths[n-1]}
	}
	ui.Row(c).Background(t.Background).Padding(7, 14).Gap(12).AlignItems(ui.Center).Children(func() {
		ui.Box(c).Grow(1).Clip().Children(func() {
			if ui.Breadcrumbs(c, labels, &s.crumbIdx).Label("路径导航").Changed() {
				if s.crumbIdx >= 0 && s.crumbIdx < len(paths) {
					s.navigate(paths[s.crumbIdx], true)
				}
			}
		})
		if ui.SearchField(c, &s.search).Label("筛选当前文件夹").Placeholder("筛选子文件夹").Width(210).Shrink(0).Changed() {
			s.applyFilter(false)
		}
	})
}

func (s *pickerState) sidebar(c *ui.Context, t *ui.Theme) {
	ui.Scroll(c).Width(204).Shrink(0).FillHeight().Background(t.Surface).Padding(10, 8).Gap(4).Children(func() {
		if len(s.places) > 0 {
			ui.Text(c, "快捷位置").FontSize(11.5).Bold().TextColor(t.TextMuted).Padding(2, 8)
			for _, p := range s.places {
				s.sidebarItem(c, t, p)
			}
		}
		if len(s.drives) > 0 {
			ui.Text(c, "此电脑").FontSize(11.5).Bold().TextColor(t.TextMuted).Padding(10, 8, 2, 8)
			for _, d := range s.drives {
				s.sidebarItem(c, t, d)
			}
		}
	})
}

func (s *pickerState) sidebarItem(c *ui.Context, t *ui.Theme, item place) {
	active := strings.EqualFold(filepath.Clean(s.currentDir), filepath.Clean(item.Path))
	bg := ui.Transparent
	fg := t.Text
	iconColor := t.TextMuted
	if active {
		bg = t.Selection
		fg = t.Accent
		iconColor = t.Accent
	}
	btn := ui.ButtonBase(c).
		Label(item.Label).
		FillWidth().
		Padding(7, 10).
		Radius(6).
		Gap(8).
		AlignItems(ui.Center).
		Background(bg).
		TextColor(fg).
		Children(func() {
			ui.Icon(c, iconForPlace(item.Kind)).TextColor(iconColor).Shrink(0)
			ui.Text(c, item.Label).SingleLine().Grow(1)
		})
	if !active {
		if btn.Pressed() {
			btn.Background(t.SurfacePressed)
		} else if btn.Hovered() {
			btn.Background(t.SurfaceHover)
		}
	}
	if btn.Clicked() {
		s.navigate(item.Path, true)
	}
}

func (s *pickerState) folderPane(c *ui.Context, t *ui.Theme) {
	ui.Column(c).Grow(1).FillHeight().Background(t.Background).Children(func() {
		if s.readErr != "" {
			ui.Column(c).Fill().Center().Padding(24).Gap(10).Children(func() {
				ui.Text(c, s.readErr).TextColor(t.Danger)
				if s.canGoUp() {
					if ui.Button(c, "返回上一级").Clicked() {
						s.goUp()
					}
				}
			})
			return
		}

		s.listState.Key = func(i int) any { return s.filtered[i].Path }
		s.listState.Label = func(i int) string { return s.filtered[i].Name }
		s.listState.Selected = &s.selectedRow
		s.listState.SelectionColor = t.Selection
		s.listState.SelectionTextColor = t.Text

		list := ui.List(c, &s.listState, len(s.filtered), func(i int) {
			entry := s.filtered[i]
			ui.Row(c).FillWidth().Padding(7, 14).Gap(10).AlignItems(ui.Center).Children(func() {
				iconColor := t.Accent
				nameColor := t.Text
				if entry.Hidden {
					iconColor = t.TextMuted
					nameColor = t.TextMuted
				}
				ui.Icon(c, icoFolder).TextColor(iconColor).Shrink(0)
				ui.Text(c, entry.Name).TextColor(nameColor).SingleLine().Grow(1)
				if !entry.ModTime.IsZero() {
					ui.Text(c, entry.ModTime.Format("2006-01-02 15:04")).FontSize(12).TextColor(t.TextMuted).SingleLine().Shrink(0)
				}
			})
		}).Grow(1).Padding(6, 0).Children(func() {
			if len(s.filtered) == 0 {
				msg := "此文件夹中没有子文件夹"
				if strings.TrimSpace(s.search) != "" {
					msg = "没有匹配筛选条件的子文件夹"
				}
				ui.Column(c).Fill().Center().Padding(24).Gap(6).Children(func() {
					ui.Text(c, msg).TextColor(t.TextMuted)
					ui.Text(c, "可以直接点击右下角“"+s.confirmLabel+"”选用当前目录").FontSize(12).TextColor(t.TextMuted)
				})
			}
		})

		if list.Submitted() && s.selectedRow >= 0 && s.selectedRow < len(s.filtered) {
			s.navigate(s.filtered[s.selectedRow].Path, true)
		}
	})
}

func (s *pickerState) footerBar(c *ui.Context, t *ui.Theme) {
	target := s.targetDir()
	ui.Column(c).Background(t.Surface).Padding(10, 14).Gap(8).Children(func() {
		ui.Row(c).Gap(8).AlignItems(ui.Center).Children(func() {
			ui.Text(c, "已选位置：").FontSize(12).TextColor(t.TextMuted).Shrink(0)
			ui.Text(c, target).FontSize(12.5).Bold().SingleLine().Grow(1)
		})
		ui.Row(c).Gap(10).AlignItems(ui.Center).Children(func() {
			if ui.Checkbox(c, &s.showHidden, "显示隐藏文件夹").Changed() {
				s.reload()
			}
			ui.Box(c).Grow(1)
			if ui.Button(c, "取消").Padding(7, 16).Clicked() {
				s.cancel()
			}
			if ui.PrimaryButton(c, s.confirmLabel).Padding(7, 18).Clicked() {
				s.confirm()
			}
		})
	})
}

func (s *pickerState) newFolderModal(c *ui.Context, t *ui.Theme) {
	ui.Modal(c, &s.newFolderOpen, func() {
		ui.Column(c).Width(360).Gap(12).Children(func() {
			ui.Text(c, "新建文件夹").FontSize(16).Bold()
			ui.Text(c, "位置："+s.currentDir).FontSize(12).TextColor(t.TextMuted).SingleLine()
			in := ui.TextInput(c.Key(s.newFolderKey), &s.newFolderName).
				Label("新文件夹名称").
				Placeholder("请输入文件夹名称").
				AutoFocus().
				FillWidth()
			if in.Changed() {
				s.newFolderErr = ""
			}
			if in.Submitted() {
				s.submitNewFolder()
			}
			if s.newFolderErr != "" {
				ui.Text(c, s.newFolderErr).FontSize(12).TextColor(t.Danger)
			}
			ui.Row(c).Gap(8).Justify(ui.End).Children(func() {
				if ui.Button(c, "取消").Clicked() {
					s.newFolderOpen = false
					s.newFolderErr = ""
				}
				if ui.PrimaryButton(c, "创建").Clicked() {
					s.submitNewFolder()
				}
			})
		})
	})
}
