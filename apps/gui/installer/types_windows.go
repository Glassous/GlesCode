package installer

import (
	"os"
	"path/filepath"
	"strings"

	"golang.org/x/sys/windows/registry"
)

const (
	AppName          = "GlesCode"
	ProgID           = "GlesCode.File"
	UninstallKeyRel  = `Software\Microsoft\Windows\CurrentVersion\Uninstall\GlesCode`
	AppPathsKeyRel   = `Software\Microsoft\Windows\CurrentVersion\App Paths\GlesCode.exe`
	ProgIDKeyRel     = `Software\Classes\` + ProgID
	AppClassKeyRel   = `Software\Classes\Applications\GlesCode.exe`
	DirShellKeyRel   = `Software\Classes\Directory\shell\GlesCode`
	DirBgShellKeyRel = `Software\Classes\Directory\Background\shell\GlesCode`
	EnvironmentRel   = `Environment`
	AppUserDataName  = "GlesCode"
)

var CodeExtensions = []string{
	".txt", ".md", ".markdown", ".json", ".jsonc", ".js", ".mjs", ".cjs", ".jsx",
	".ts", ".tsx", ".css", ".scss", ".html", ".htm", ".xml", ".yaml", ".yml",
	".toml", ".ini", ".py", ".go", ".rs", ".c", ".h", ".cpp", ".hpp", ".cs",
	".java", ".sh", ".ps1", ".bat", ".sql", ".vue",
}

type Options struct {
	Dir             string `json:"dir"`
	AddToPath       bool   `json:"addToPath"`
	ContextMenu     bool   `json:"contextMenu"`
	FileAssoc       bool   `json:"fileAssoc"`
	DesktopShortcut bool   `json:"desktopShortcut"`
}

type Progress struct {
	Percent int    `json:"percent"`
	Step    string `json:"step"`
	Detail  string `json:"detail"`
}

type Manifest struct {
	Version         string   `json:"version"`
	InstallDir      string   `json:"installDir"`
	Options         Options  `json:"options"`
	Files           []string `json:"files"`
	ExtensionsAdded []string `json:"extensionsAdded"`
}

type UninstallOptions struct {
	DeleteUserData bool `json:"deleteUserData"`
}

// System 集中管理注册表根、用户数据与快捷方式位置，测试可替换为隔离环境。
type System struct {
	Root          registry.Key
	RegBase       string
	LocalAppData  string
	AppData       string
	DesktopDir    string
	SkipBroadcast bool
}

func DefaultSystem() *System {
	local := os.Getenv("LOCALAPPDATA")
	if local == "" {
		if home := os.Getenv("USERPROFILE"); home != "" {
			local = filepath.Join(home, "AppData", "Local")
		}
	}
	roaming := os.Getenv("APPDATA")
	if roaming == "" {
		if home := os.Getenv("USERPROFILE"); home != "" {
			roaming = filepath.Join(home, "AppData", "Roaming")
		}
	}
	return &System{
		Root:         registry.CURRENT_USER,
		LocalAppData: local,
		AppData:      roaming,
	}
}

func DefaultInstallDir() string {
	base := os.Getenv("LOCALAPPDATA")
	if base == "" {
		base = filepath.Join(os.Getenv("USERPROFILE"), "AppData", "Local")
	}
	return filepath.Join(base, "Programs", AppName)
}

func joinReg(parts ...string) string {
	clean := make([]string, 0, len(parts))
	for _, p := range parts {
		p = strings.Trim(p, `\`)
		if p != "" {
			clean = append(clean, p)
		}
	}
	return strings.Join(clean, `\`)
}

func (s *System) regPath(rel string) string {
	return joinReg(s.RegBase, rel)
}

func (s *System) createKey(rel string) (registry.Key, error) {
	k, _, err := registry.CreateKey(s.Root, s.regPath(rel), registry.ALL_ACCESS)
	return k, err
}

func (s *System) openKey(rel string) (registry.Key, error) {
	return registry.OpenKey(s.Root, s.regPath(rel), registry.QUERY_VALUE|registry.SET_VALUE)
}

func (s *System) userDataDir() string {
	return filepath.Join(s.LocalAppData, AppUserDataName)
}

func (s *System) manifestPath() string {
	return filepath.Join(s.userDataDir(), "install.json")
}

func (s *System) startMenuDir() string {
	return filepath.Join(s.AppData, "Microsoft", "Windows", "Start Menu", "Programs", AppName)
}
