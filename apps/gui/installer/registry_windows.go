package installer

import (
	"errors"
	"fmt"
	"path/filepath"
	"strings"

	"golang.org/x/sys/windows/registry"
)

func setDefault(k registry.Key, value string) error {
	return k.SetStringValue("", value)
}

func writeShellCommand(s *System, rel, sub, label, icon, cmd string) error {
	k, err := s.createKey(rel)
	if err != nil {
		return err
	}
	defer func() { k.Close() }()
	if sub != "" {
		// ProgID / Applications 的标准打开命令位于 <根键>\shell\open\command。
		k.Close()
		k, err = s.createKey(rel + `\` + sub)
		if err != nil {
			return err
		}
		defer k.Close()
	}
	if err = setDefault(k, label); err != nil {
		return err
	}
	if icon != "" {
		if err = k.SetStringValue("Icon", icon); err != nil {
			return err
		}
	}
	ck, _, err := registry.CreateKey(k, "command", registry.ALL_ACCESS)
	if err != nil {
		return err
	}
	defer ck.Close()
	return setDefault(ck, cmd)
}

func (s *System) applyRegistry(opts Options, dir, version string, estimatedKB uint32) ([]string, error) {
	exe := filepath.Join(dir, "GlesCode.exe")
	icon := exe + ",0"

	uk, err := s.createKey(UninstallKeyRel)
	if err != nil {
		return nil, fmt.Errorf("写入卸载注册表失败：%w", err)
	}
	uninstExe := filepath.Join(dir, "Uninstall.exe")
	uninstCmd := `"` + uninstExe + `"`
	pairs := [][2]string{
		{"DisplayName", AppName},
		{"DisplayVersion", version},
		{"Publisher", AppName},
		{"DisplayIcon", icon},
		{"UninstallString", uninstCmd},
		{"QuietUninstallString", uninstCmd + " /S"},
		{"InstallLocation", dir},
	}
	for _, p := range pairs {
		if err := uk.SetStringValue(p[0], p[1]); err != nil {
			uk.Close()
			return nil, err
		}
	}
	_ = uk.SetDWordValue("EstimatedSize", estimatedKB)
	_ = uk.SetDWordValue("NoModify", 1)
	_ = uk.SetDWordValue("NoRepair", 1)
	_ = uk.SetDWordValue("Language", 2052)
	uk.Close()

	apk, err := s.createKey(AppPathsKeyRel)
	if err != nil {
		return nil, err
	}
	if err = setDefault(apk, exe); err == nil {
		err = apk.SetStringValue("Path", dir)
	}
	apk.Close()
	if err != nil {
		return nil, err
	}

	// 清理旧勾选但本次关闭的项。
	_ = s.removeContextMenu()
	_ = s.removeFileAssoc(nil)

	if opts.ContextMenu {
		if err := writeShellCommand(s, DirShellKeyRel, "", "使用 GlesCode 打开", icon, `"`+exe+`" "%1"`); err != nil {
			return nil, err
		}
		if err := writeShellCommand(s, DirBgShellKeyRel, "", "使用 GlesCode 打开", icon, `"`+exe+`" "%V"`); err != nil {
			return nil, err
		}
	}

	var added []string
	if opts.FileAssoc {
		progOpen := `"` + exe + `" "%1"`
		pk, err := s.createKey(ProgIDKeyRel)
		if err != nil {
			return nil, err
		}
		_ = setDefault(pk, "GlesCode 代码文件")
		_ = pk.SetStringValue("Icon", icon)
		pk.Close()
		ik, err := s.createKey(AppClassKeyRel)
		if err != nil {
			return nil, err
		}
		_ = ik.SetStringValue("Icon", icon)
		ik.Close()
		if err := writeShellCommand(s, ProgIDKeyRel, `shell\open`, "GlesCode", "", progOpen); err != nil {
			return nil, err
		}
		if err := writeShellCommand(s, AppClassKeyRel, `shell\open`, AppName, "", progOpen); err != nil {
			return nil, err
		}
		st, err := s.createKey(AppClassKeyRel + `\SupportedTypes`)
		if err != nil {
			return nil, err
		}
		for _, ext := range CodeExtensions {
			_ = st.SetStringValue(ext, "")
		}
		st.Close()

		for _, ext := range CodeExtensions {
			ok, err := s.createKey(`Software\Classes\` + ext + `\OpenWithProgids`)
			if err != nil {
				return added, err
			}
			err = ok.SetStringValue(ProgID, "")
			ok.Close()
			if err != nil {
				return added, err
			}
			added = append(added, ext)
		}
	}
	return added, nil
}

func (s *System) removeContextMenu() error {
	return errors.Join(
		s.deleteSubKey(DirShellKeyRel),
		s.deleteSubKey(DirBgShellKeyRel),
	)
}

func (s *System) deleteSubKey(rel string) error {
	full := s.regPath(rel)
	parentPath, leaf := "", full
	if i := strings.LastIndexByte(full, '\\'); i >= 0 {
		parentPath, leaf = full[:i], full[i+1:]
	}
	pk, err := registry.OpenKey(s.Root, parentPath, 0x10000|registry.ENUMERATE_SUB_KEYS)
	if err != nil {
		return nil
	}
	defer pk.Close()
	return deleteTreeAt(pk, leaf)
}

func (s *System) removeFileAssoc(exts []string) error {
	if exts == nil {
		exts = CodeExtensions
	}
	for _, ext := range exts {
		k, err := s.openKey(`Software\Classes\` + ext + `\OpenWithProgids`)
		if err != nil {
			continue
		}
		_ = k.DeleteValue(ProgID)
		k.Close()
	}
	return errors.Join(
		s.deleteSubKey(ProgIDKeyRel),
		s.deleteSubKey(AppClassKeyRel),
	)
}

func (s *System) deleteTree(rel string) error {
	full := s.regPath(rel)
	parentPath, leaf := "", full
	if i := strings.LastIndexByte(full, '\\'); i >= 0 {
		parentPath, leaf = full[:i], full[i+1:]
	}
	pk, err := registry.OpenKey(s.Root, parentPath, 0x10000|registry.ENUMERATE_SUB_KEYS)
	if err != nil {
		return nil
	}
	defer pk.Close()
	return deleteTreeAt(pk, leaf)
}

func deleteTreeAt(parent registry.Key, sub string) error {
	k, err := registry.OpenKey(parent, sub, registry.ENUMERATE_SUB_KEYS|0x10000)
	if err != nil {
		return nil
	}
	names, _ := k.ReadSubKeyNames(-1)
	for _, name := range names {
		_ = deleteTreeAt(k, name)
	}
	k.Close()
	return registry.DeleteKey(parent, sub)
}

func (s *System) removeRegistry(exts []string) error {
	_ = s.removeContextMenu()
	_ = s.removeFileAssoc(exts)
	_ = s.deleteSubKey(AppPathsKeyRel)
	return s.deleteTree(UninstallKeyRel)
}

func (s *System) installedLocation() (string, bool) {
	uk, err := registry.OpenKey(s.Root, s.regPath(UninstallKeyRel), registry.QUERY_VALUE)
	if err != nil {
		return "", false
	}
	defer uk.Close()
	loc, _, err := uk.GetStringValue("InstallLocation")
	if err != nil || loc == "" {
		return "", false
	}
	return loc, true
}
