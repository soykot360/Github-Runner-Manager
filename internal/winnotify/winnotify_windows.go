// Package winnotify shows a Windows notification with the shell's own function.
package winnotify

import (
	"fmt"
	"os"
	"runtime"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
)

var (
	user32          = windows.NewLazySystemDLL("user32.dll")
	shell32         = windows.NewLazySystemDLL("shell32.dll")
	createWindow    = user32.NewProc("CreateWindowExW")
	destroyWindow   = user32.NewProc("DestroyWindow")
	loadIcon        = user32.NewProc("LoadIconW")
	destroyIcon     = user32.NewProc("DestroyIcon")
	extractIcon     = shell32.NewProc("ExtractIconExW")
	shellNotifyIcon = shell32.NewProc("Shell_NotifyIconW")
)

const (
	nimAdd, nimDelete = 0, 2
	nifIcon, nifTip   = 0x2, 0x4
	nifInfo           = 0x10
	niifWarning       = 0x2
	idiApplication    = 32512
	hwndMessage       = ^uintptr(2) // HWND_MESSAGE, -3: a window that is never shown and gets no broadcasts
	shown             = 15 * time.Second
	name              = "GitHub Runner Manager"
)

// iconData is NOTIFYICONDATAW.
type iconData struct {
	size        uint32
	window      uintptr
	id          uint32
	flags       uint32
	callback    uint32
	icon        uintptr
	tip         [128]uint16
	state       uint32
	stateMask   uint32
	info        [256]uint16
	version     uint32
	title       [64]uint16
	infoFlags   uint32
	guid        windows.GUID
	balloonIcon uintptr
}

// Show puts up a notification and returns once Windows has accepted it. It
// belongs to an icon in the notification area that goes away after it.
func Show(title, body string) error {
	accepted := make(chan error, 1)
	go func() {
		runtime.LockOSThread() // a window belongs to the thread that made it
		defer runtime.UnlockOSThread()
		class, _ := windows.UTF16PtrFromString("STATIC")
		window, _, err := createWindow.Call(0, uintptr(unsafe.Pointer(class)), 0, 0, 0, 0, 0, 0, hwndMessage, 0, 0, 0)
		if window == 0 {
			accepted <- fmt.Errorf("could not prepare a notification: %w", err)
			return
		}
		defer destroyWindow.Call(window)
		data := iconData{window: window, id: 1, flags: nifIcon | nifTip | nifInfo, infoFlags: niifWarning}
		data.size = uint32(unsafe.Sizeof(data))
		fill(data.tip[:], name)
		fill(data.title[:], title)
		fill(data.info[:], body)
		if exe, err := os.Executable(); err == nil {
			if path, err := windows.UTF16PtrFromString(exe); err == nil {
				extractIcon.Call(uintptr(unsafe.Pointer(path)), 0, 0, uintptr(unsafe.Pointer(&data.icon)), 1)
			}
		}
		if data.icon != 0 {
			defer destroyIcon.Call(data.icon)
		} else {
			data.icon, _, _ = loadIcon.Call(0, idiApplication)
		}
		if ok, _, err := shellNotifyIcon.Call(nimAdd, uintptr(unsafe.Pointer(&data))); ok == 0 {
			accepted <- fmt.Errorf("Windows did not show the notification: %w", err)
			return
		}
		accepted <- nil
		time.Sleep(shown)
		shellNotifyIcon.Call(nimDelete, uintptr(unsafe.Pointer(&data)))
	}()
	return <-accepted
}

// fill copies text into a fixed field that ends with a zero, cutting it to fit.
func fill(field []uint16, text string) {
	encoded := windows.StringToUTF16(text)
	copy(field[:len(field)-1], encoded)
}
