package winnotify

import (
	"runtime"
	"strings"
	"testing"
	"unsafe"

	"golang.org/x/sys/windows"
)

func TestFields(t *testing.T) {
	if size := unsafe.Sizeof(iconData{}); size != 976 { // NOTIFYICONDATAW on 64-bit Windows
		t.Fatalf("size = %d", size)
	}
	var data iconData
	fill(data.title[:], "build-01")
	fill(data.info[:], strings.Repeat("x", 300))
	if got := windows.UTF16ToString(data.title[:]); got != "build-01" {
		t.Fatalf("title = %q", got)
	}
	if got := windows.UTF16ToString(data.info[:]); len(got) != 255 {
		t.Fatalf("a long text became %d characters", len(got))
	}
}

func TestShow(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	// What this computer's shell accepts at all: a CI machine may have no working notification area.
	class, _ := windows.UTF16PtrFromString("STATIC")
	accepts := func(parent, flags uintptr) bool {
		window, _, err := createWindow.Call(0, uintptr(unsafe.Pointer(class)), 0, 0, 0, 0, 0, 0, parent, 0, 0, 0)
		if window == 0 {
			t.Fatal(err)
		}
		defer destroyWindow.Call(window)
		data := iconData{window: window, id: 1, flags: uint32(flags)}
		data.size = uint32(unsafe.Sizeof(data))
		data.icon, _, _ = loadIcon.Call(0, idiApplication)
		fill(data.title[:], "test")
		fill(data.info[:], "test")
		ok, _, err := shellNotifyIcon.Call(nimAdd, uintptr(unsafe.Pointer(&data)))
		t.Logf("parent %x, flags %x: accepted %d (%v)", parent, flags, ok, err)
		if ok != 0 {
			shellNotifyIcon.Call(nimDelete, uintptr(unsafe.Pointer(&data)))
		}
		return ok != 0
	}
	plain := accepts(0, nifIcon)
	accepts(hwndMessage, nifIcon)
	accepts(0, nifIcon|nifInfo)
	accepts(hwndMessage, nifIcon|nifInfo)
	err := Show("build-01", "The runner service is stopped")
	if err != nil && !plain {
		t.Skip("the shell here takes no icon at all: ", err)
	}
	if err != nil {
		t.Fatal(err)
	}
}
