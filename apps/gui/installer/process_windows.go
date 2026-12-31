package installer

import (
	"os"
	"path/filepath"
	"strings"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
)

var (
	user32Proc       = windows.NewLazySystemDLL("user32.dll")
	procSendMessageW = user32Proc.NewProc("SendMessageTimeoutW")
)

func pathInside(dir, target string) bool {
	rel, err := filepath.Rel(dir, target)
	if err != nil || filepath.IsAbs(rel) {
		return false
	}
	return rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator))
}

// RunningPIDs 返回可执行文件位于 dir 下且非当前进程的 PID 列表。
func RunningPIDs(dir string) ([]uint32, error) {
	dir, err := filepath.Abs(dir)
	if err != nil {
		return nil, err
	}
	snap, err := windows.CreateToolhelp32Snapshot(windows.TH32CS_SNAPPROCESS, 0)
	if err != nil {
		return nil, err
	}
	defer windows.CloseHandle(snap)

	self := uint32(os.Getpid())
	var out []uint32
	var pe windows.ProcessEntry32
	pe.Size = uint32(unsafe.Sizeof(pe))
	if err := windows.Process32First(snap, &pe); err != nil {
		return nil, err
	}
	for {
		pid := pe.ProcessID
		if pid != 0 && pid != self {
			h, err := windows.OpenProcess(windows.PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
			if err == nil {
				buf := make([]uint16, 32768)
				n := uint32(len(buf))
				if windows.QueryFullProcessImageName(h, 0, &buf[0], &n) == nil {
					if pathInside(dir, windows.UTF16ToString(buf[:n])) {
						out = append(out, pid)
					}
				}
				windows.CloseHandle(h)
			}
		}
		if err := windows.Process32Next(snap, &pe); err != nil {
			break
		}
	}
	return out, nil
}

func sendCloseToWindows(pids map[uint32]bool) {
	cb := windows.NewCallback(func(hwnd windows.HWND, _ uintptr) uintptr {
		var pid uint32
		windows.GetWindowThreadProcessId(hwnd, &pid)
		if pids[pid] {
			// WM_CLOSE=0x0010, SMTO_ABORTIFHUNG=0x0002
			procSendMessageW.Call(uintptr(hwnd), 0x0010, 0, 0, 0x0002, 1000, 0)
		}
		return 1
	})
	windows.EnumWindows(cb, unsafe.Pointer(nil))
}

// CloseRunningProcesses 先优雅 WM_CLOSE 再强制结束目标目录下残留进程。
func CloseRunningProcesses(dir string) error {
	pids, err := RunningPIDs(dir)
	if err != nil || len(pids) == 0 {
		return err
	}
	target := map[uint32]bool{}
	for _, pid := range pids {
		target[pid] = true
	}
	sendCloseToWindows(target)
	waitPIDsExit(target, 4*time.Second)

	for pid := range target {
		h, err := windows.OpenProcess(windows.PROCESS_TERMINATE|windows.SYNCHRONIZE, false, pid)
		if err != nil {
			continue
		}
		if r, _ := windows.WaitForSingleObject(h, 0); r != windows.WAIT_OBJECT_0 {
			_ = windows.TerminateProcess(h, 1)
			_, _ = windows.WaitForSingleObject(h, 3000)
		}
		windows.CloseHandle(h)
	}
	return nil
}

func waitPIDsExit(pids map[uint32]bool, timeout time.Duration) {
	deadline := time.Now().Add(timeout)
	for len(pids) > 0 && time.Now().Before(deadline) {
		for pid := range pids {
			h, err := windows.OpenProcess(windows.SYNCHRONIZE, false, pid)
			if err != nil {
				delete(pids, pid)
				continue
			}
			r, _ := windows.WaitForSingleObject(h, 0)
			windows.CloseHandle(h)
			if r == windows.WAIT_OBJECT_0 {
				delete(pids, pid)
			}
		}
		if len(pids) > 0 {
			time.Sleep(150 * time.Millisecond)
		}
	}
}
