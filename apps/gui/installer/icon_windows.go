package installer

import _ "embed"

//go:embed icon.png
var iconPNG []byte

// IconPNG 返回窗口与安装器共用的 PNG 图标。
func IconPNG() []byte { return iconPNG }
