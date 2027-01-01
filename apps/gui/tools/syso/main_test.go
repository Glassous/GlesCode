package main

import (
	"encoding/binary"
	"os"
	"path/filepath"
	"testing"
)

func TestGenerateIconSysoFromRepoIcon(t *testing.T) {
	icoPath := filepath.Join("..", "..", "icon.ico")
	raw, err := os.ReadFile(icoPath)
	if err != nil {
		t.Fatalf("read icon.ico: %v", err)
	}
	frames, err := parseICO(raw)
	if err != nil {
		t.Fatalf("parseICO: %v", err)
	}
	if len(frames) == 0 {
		t.Fatal("expected at least one icon frame")
	}
	coff, err := generateIconSyso(raw)
	if err != nil {
		t.Fatalf("generateIconSyso: %v", err)
	}
	if got := binary.LittleEndian.Uint16(coff[0:2]); got != imageFileMachineAMD64 {
		t.Fatalf("machine = 0x%x, want 0x%x", got, imageFileMachineAMD64)
	}
	if got := binary.LittleEndian.Uint16(coff[2:4]); got != 1 {
		t.Fatalf("sections = %d, want 1", got)
	}
	secName := string(coff[20:25])
	if secName != ".rsrc" {
		t.Fatalf("section name = %q, want .rsrc", secName)
	}
	relocCount := int(binary.LittleEndian.Uint16(coff[52:54]))
	if relocCount != len(frames)+1 {
		t.Fatalf("relocCount = %d, want %d", relocCount, len(frames)+1)
	}
}
