package runners

import (
	"fmt"
	"runtime"
	"unsafe"

	"golang.org/x/sys/windows"
)

func numCPU() int { return runtime.NumCPU() }

func diskSpace(p string) (free, total uint64, err error) {
	ptr, err := windows.UTF16PtrFromString(p)
	if err != nil {
		return 0, 0, err
	}
	var avail, tot, all uint64
	if err := windows.GetDiskFreeSpaceEx(ptr, &avail, &tot, &all); err != nil {
		return 0, 0, err
	}
	return avail, tot, nil
}

func mountOptions(string) string { return "" }

// loadAverage: Windows has no load average.
func loadAverage() float64 { return -1 }

type memoryStatusEx struct {
	Length               uint32
	MemoryLoad           uint32
	TotalPhys            uint64
	AvailPhys            uint64
	TotalPageFile        uint64
	AvailPageFile        uint64
	TotalVirtual         uint64
	AvailVirtual         uint64
	AvailExtendedVirtual uint64
}

var globalMemoryStatusEx = windows.NewLazySystemDLL("kernel32.dll").NewProc("GlobalMemoryStatusEx")

func memory() (total, available uint64, err error) {
	m := memoryStatusEx{}
	m.Length = uint32(unsafe.Sizeof(m))
	if r, _, callErr := globalMemoryStatusEx.Call(uintptr(unsafe.Pointer(&m))); r == 0 {
		return 0, 0, fmt.Errorf("GlobalMemoryStatusEx: %w", callErr)
	}
	return m.TotalPhys, m.AvailPhys, nil
}
