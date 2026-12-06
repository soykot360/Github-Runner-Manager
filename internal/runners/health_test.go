package runners

import (
	"errors"
	"strings"
	"testing"
)

// A denied or nonsensical memory query is reported as unavailable, never as
// a percentage or a low-memory alert.
func TestHostHealthMemoryUnavailable(t *testing.T) {
	old := hostMemory
	t.Cleanup(func() { hostMemory = old })
	for name, c := range map[string]struct {
		total, avail uint64
		err          error
		want         string
	}{
		"denied":         {err: errors.New("access denied"), want: "access denied"},
		"no total":       {avail: 1 << 30, want: "available of 0"},
		"more than all":  {total: 1 << 30, avail: 2 << 30, want: "available of"},
		"known and fine": {total: 8 << 30, avail: 4 << 30},
		"known and low":  {total: 8 << 30, avail: 1 << 20},
	} {
		hostMemory = func() (uint64, uint64, error) { return c.total, c.avail, c.err }
		h := HostHealth(nil)
		low := false
		for _, a := range h.Alerts {
			low = low || a.Name == "Low memory"
		}
		switch {
		case c.want != "":
			if !strings.Contains(h.Memory.Unavailable, c.want) || h.Memory.Total != 0 || h.Memory.Available != 0 || low {
				t.Errorf("%s: %+v low=%v", name, h.Memory, low)
			}
		case h.Memory.Unavailable != "" || h.Memory.Total != c.total || low != (name == "known and low"):
			t.Errorf("%s: %+v low=%v", name, h.Memory, low)
		}
	}
}
