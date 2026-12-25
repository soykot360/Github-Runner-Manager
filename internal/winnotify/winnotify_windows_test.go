package winnotify

import (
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
	if window, _, _ := user32.NewProc("GetShellWindow").Call(); window == 0 {
		t.Skip("no Windows shell is running")
	}
	if err := Show("build-01", "The runner service is stopped"); err != nil {
		t.Fatal(err)
	}
}
