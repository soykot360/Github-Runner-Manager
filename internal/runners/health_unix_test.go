//go:build linux || darwin

package runners

import (
	"strings"
	"testing"
)

func TestParseMemoryStats(t *testing.T) {
	total, avail, err := parseMeminfo(strings.NewReader("MemTotal:       16384 kB\nMemFree: 1 kB\nMemAvailable:    8192 kB\n"))
	if err != nil || total != 16384<<10 || avail != 8192<<10 {
		t.Fatalf("meminfo: %d %d %v", total, avail, err)
	}
	if _, _, err := parseMeminfo(strings.NewReader("MemTotal: 16384 kB\n")); err == nil {
		t.Fatal("meminfo without MemAvailable must be unavailable, not 0 bytes free")
	}
	avail, err = parseVMStat("Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:      10.\nPages inactive:  5.\nPages speculative: 1.\n")
	if err != nil || avail != 16*16384 {
		t.Fatalf("vm_stat: %d %v", avail, err)
	}
	for _, bad := range []string{"", "Pages free: lots.\n"} {
		if _, err := parseVMStat(bad); err == nil {
			t.Fatalf("vm_stat %q accepted", bad)
		}
	}
}
