// 生成 Windows x64 COFF 图标资源对象 (.syso)，无需外部 windres/rsrc 工具。
package main

import (
	"bytes"
	"encoding/binary"
	"errors"
	"flag"
	"fmt"
	"os"
	"path/filepath"
)

const (
	rtIcon      = 3
	rtGroupIcon = 14

	imageFileMachineAMD64 = 0x8664
	imageRelAMD64Addr32NB = 3
	imageSymClassStatic   = 3
	scnInitializedRead    = 0x40000040
)

type icoFrame struct {
	width, height, colorCount, reserved byte
	planes, bitCount                    uint16
	data                                []byte
}

func parseICO(raw []byte) ([]icoFrame, error) {
	if len(raw) < 6 {
		return nil, errors.New("ico 文件过短")
	}
	reserved := binary.LittleEndian.Uint16(raw[0:2])
	typ := binary.LittleEndian.Uint16(raw[2:4])
	count := int(binary.LittleEndian.Uint16(raw[4:6]))
	if reserved != 0 || typ != 1 || count == 0 {
		return nil, fmt.Errorf("无效的 ico 头：reserved=%d type=%d count=%d", reserved, typ, count)
	}
	if len(raw) < 6+count*16 {
		return nil, errors.New("ico 目录项不完整")
	}
	frames := make([]icoFrame, 0, count)
	for i := 0; i < count; i++ {
		o := 6 + i*16
		size := binary.LittleEndian.Uint32(raw[o+8 : o+12])
		off := binary.LittleEndian.Uint32(raw[o+12 : o+16])
		if uint64(off)+uint64(size) > uint64(len(raw)) || size == 0 {
			return nil, fmt.Errorf("ico 第 %d 帧数据越界", i)
		}
		frames = append(frames, icoFrame{
			width:      raw[o],
			height:     raw[o+1],
			colorCount: raw[o+2],
			reserved:   raw[o+3],
			planes:     binary.LittleEndian.Uint16(raw[o+4 : o+6]),
			bitCount:   binary.LittleEndian.Uint16(raw[o+6 : o+8]),
			data:       raw[off : off+size],
		})
	}
	return frames, nil
}

func buildGroupIconData(frames []icoFrame) []byte {
	var b bytes.Buffer
	_ = binary.Write(&b, binary.LittleEndian, uint16(0)) // reserved
	_ = binary.Write(&b, binary.LittleEndian, uint16(1)) // type = icon
	_ = binary.Write(&b, binary.LittleEndian, uint16(len(frames)))
	for i, f := range frames {
		b.WriteByte(f.width)
		b.WriteByte(f.height)
		b.WriteByte(f.colorCount)
		b.WriteByte(f.reserved)
		_ = binary.Write(&b, binary.LittleEndian, f.planes)
		_ = binary.Write(&b, binary.LittleEndian, f.bitCount)
		_ = binary.Write(&b, binary.LittleEndian, uint32(len(f.data)))
		_ = binary.Write(&b, binary.LittleEndian, uint16(i+1))
	}
	return b.Bytes()
}

type resLeaf struct {
	id   uint32
	data []byte
}

type resType struct {
	id     uint32
	leaves []resLeaf
}

func align4(n uint32) uint32 { return (n + 3) &^ 3 }

func buildRsrcSection(types []resType) (section []byte, relocOffsets []uint32) {
	// 计算各层目录表与数据条目的偏移（均相对于 .rsrc 节开头）。
	// 1) Root dir: 16 + len(types)*8
	rootSize := uint32(16 + len(types)*8)
	// 2) Type-level name/id dirs
	typeDirOff := make([]uint32, len(types))
	cur := rootSize
	for i, t := range types {
		typeDirOff[i] = cur
		cur += uint32(16 + len(t.leaves)*8)
	}
	// 3) Leaf-level language dirs (每项 1 个语言条目：16 + 8 = 24 字节)
	langDirOff := make([][]uint32, len(types))
	for i, t := range types {
		langDirOff[i] = make([]uint32, len(t.leaves))
		for j := range t.leaves {
			langDirOff[i][j] = cur
			cur += 24
		}
	}
	// 4) IMAGE_RESOURCE_DATA_ENTRY 表（每项 16 字节）
	dataEntryOff := make([][]uint32, len(types))
	for i, t := range types {
		dataEntryOff[i] = make([]uint32, len(t.leaves))
		for j := range t.leaves {
			dataEntryOff[i][j] = cur
			cur += 16
		}
	}
	// 5) 实际资源数据（4 字节对齐）
	dataOff := make([][]uint32, len(types))
	for i, t := range types {
		dataOff[i] = make([]uint32, len(t.leaves))
		for j, leaf := range t.leaves {
			cur = align4(cur)
			dataOff[i][j] = cur
			cur += uint32(len(leaf.data))
		}
	}
	totalSize := align4(cur)
	buf := make([]byte, totalSize)

	writeDirHeader := func(off uint32, idEntries uint16) {
		binary.LittleEndian.PutUint16(buf[off+14:off+16], idEntries)
	}
	writeDirEntry := func(off uint32, id, target uint32, isSubdir bool) {
		binary.LittleEndian.PutUint32(buf[off:off+4], id)
		if isSubdir {
			target |= 0x80000000
		}
		binary.LittleEndian.PutUint32(buf[off+4:off+8], target)
	}

	// Root
	writeDirHeader(0, uint16(len(types)))
	for i, t := range types {
		writeDirEntry(16+uint32(i)*8, t.id, typeDirOff[i], true)
	}
	// Type dirs
	for i, t := range types {
		writeDirHeader(typeDirOff[i], uint16(len(t.leaves)))
		for j, leaf := range t.leaves {
			writeDirEntry(typeDirOff[i]+16+uint32(j)*8, leaf.id, langDirOff[i][j], true)
		}
	}
	// Language dirs (0x0409 English-US / 0x0000 neutral; 使用 0x0409 与标准 rsrc 一致)
	for i, t := range types {
		for j := range t.leaves {
			writeDirHeader(langDirOff[i][j], 1)
			writeDirEntry(langDirOff[i][j]+16, 0x0409, dataEntryOff[i][j], false)
		}
	}
	// Data entries + relocations + payload bytes
	for i, t := range types {
		for j, leaf := range t.leaves {
			eo := dataEntryOff[i][j]
			binary.LittleEndian.PutUint32(buf[eo:eo+4], dataOff[i][j])
			binary.LittleEndian.PutUint32(buf[eo+4:eo+8], uint32(len(leaf.data)))
			relocOffsets = append(relocOffsets, eo)
			copy(buf[dataOff[i][j]:], leaf.data)
		}
	}
	return buf, relocOffsets
}

func buildCOFF(rsrc []byte, relocOffsets []uint32) []byte {
	const (
		fileHdrSize    = 20
		sectionHdrSize = 40
		relocSize      = 10
		symSize        = 18
	)
	rawOff := uint32(fileHdrSize + sectionHdrSize)
	relocOff := rawOff + uint32(len(rsrc))
	symOff := relocOff + uint32(len(relocOffsets))*relocSize

	var out bytes.Buffer
	// IMAGE_FILE_HEADER
	_ = binary.Write(&out, binary.LittleEndian, uint16(imageFileMachineAMD64))
	_ = binary.Write(&out, binary.LittleEndian, uint16(1)) // NumberOfSections
	_ = binary.Write(&out, binary.LittleEndian, uint32(0)) // TimeDateStamp
	_ = binary.Write(&out, binary.LittleEndian, symOff)    // PointerToSymbolTable
	_ = binary.Write(&out, binary.LittleEndian, uint32(1)) // NumberOfSymbols
	_ = binary.Write(&out, binary.LittleEndian, uint16(0)) // SizeOfOptionalHeader
	_ = binary.Write(&out, binary.LittleEndian, uint16(0)) // Characteristics

	// IMAGE_SECTION_HEADER (.rsrc)
	var name [8]byte
	copy(name[:], ".rsrc")
	out.Write(name[:])
	_ = binary.Write(&out, binary.LittleEndian, uint32(0))                // VirtualSize
	_ = binary.Write(&out, binary.LittleEndian, uint32(0))                // VirtualAddress
	_ = binary.Write(&out, binary.LittleEndian, uint32(len(rsrc)))        // SizeOfRawData
	_ = binary.Write(&out, binary.LittleEndian, rawOff)                   // PointerToRawData
	_ = binary.Write(&out, binary.LittleEndian, relocOff)                 // PointerToRelocations
	_ = binary.Write(&out, binary.LittleEndian, uint32(0))                // PointerToLinenumbers
	_ = binary.Write(&out, binary.LittleEndian, uint16(len(relocOffsets))) // NumberOfRelocations
	_ = binary.Write(&out, binary.LittleEndian, uint16(0))                // NumberOfLinenumbers
	_ = binary.Write(&out, binary.LittleEndian, uint32(scnInitializedRead))

	// Section raw data
	out.Write(rsrc)

	// COFF Relocations (全部指向符号 0: .rsrc)
	for _, ro := range relocOffsets {
		_ = binary.Write(&out, binary.LittleEndian, ro)
		_ = binary.Write(&out, binary.LittleEndian, uint32(0)) // SymbolTableIndex
		_ = binary.Write(&out, binary.LittleEndian, uint16(imageRelAMD64Addr32NB))
	}

	// Symbol table: 1 条静态节符号 .rsrc
	out.Write(name[:])
	_ = binary.Write(&out, binary.LittleEndian, uint32(0))                  // Value
	_ = binary.Write(&out, binary.LittleEndian, int16(1))                   // SectionNumber (1-based)
	_ = binary.Write(&out, binary.LittleEndian, uint16(0))                  // Type
	out.WriteByte(imageSymClassStatic)                                      // StorageClass
	out.WriteByte(0)                                                        // NumberOfAuxSymbols
	_ = binary.Write(&out, binary.LittleEndian, uint32(4))                  // String table size (empty)

	return out.Bytes()
}

func generateIconSyso(icoData []byte) ([]byte, error) {
	frames, err := parseICO(icoData)
	if err != nil {
		return nil, err
	}
	iconLeaves := make([]resLeaf, len(frames))
	for i, f := range frames {
		iconLeaves[i] = resLeaf{id: uint32(i + 1), data: f.data}
	}
	types := []resType{
		{id: rtIcon, leaves: iconLeaves},
		{id: rtGroupIcon, leaves: []resLeaf{{id: 1, data: buildGroupIconData(frames)}}},
	}
	rsrc, relocs := buildRsrcSection(types)
	return buildCOFF(rsrc, relocs), nil
}

func main() {
	icoPath := flag.String("ico", "", "源 .ico 图标路径")
	outPath := flag.String("out", "", "输出 .syso 路径")
	flag.Parse()
	if *icoPath == "" || *outPath == "" {
		fmt.Fprintln(os.Stderr, "用法: syso -ico <icon.ico> -out <rsrc_windows_amd64.syso>")
		os.Exit(2)
	}
	raw, err := os.ReadFile(*icoPath)
	if err != nil {
		fmt.Fprintln(os.Stderr, "读取图标失败:", err)
		os.Exit(1)
	}
	coff, err := generateIconSyso(raw)
	if err != nil {
		fmt.Fprintln(os.Stderr, "生成资源失败:", err)
		os.Exit(1)
	}
	if err := os.MkdirAll(filepath.Dir(*outPath), 0755); err != nil {
		fmt.Fprintln(os.Stderr, "创建输出目录失败:", err)
		os.Exit(1)
	}
	if err := os.WriteFile(*outPath, coff, 0644); err != nil {
		fmt.Fprintln(os.Stderr, "写入 .syso 失败:", err)
		os.Exit(1)
	}
}
