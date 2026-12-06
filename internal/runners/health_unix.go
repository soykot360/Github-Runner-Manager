//go:build linux || darwin

package runners

import (
	"bufio"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"runtime"
	"strconv"
	"strings"
	"syscall"
)

func numCPU() int { return runtime.NumCPU() }

func diskSpace(p string) (free, total uint64, err error) {
	var st syscall.Statfs_t
	if err := syscall.Statfs(p, &st); err != nil {
		return 0, 0, err
	}
	return st.Bavail * uint64(st.Bsize), st.Blocks * uint64(st.Bsize), nil
}

// mountOptions returns the options of the mount holding p (Linux), or "".
func mountOptions(p string) string {
	f, err := os.Open("/proc/self/mountinfo")
	if err != nil {
		return ""
	}
	defer f.Close()
	best, opts := "", ""
	s := bufio.NewScanner(f)
	for s.Scan() {
		fields := strings.Fields(s.Text())
		if len(fields) < 6 {
			continue
		}
		mount := strings.ReplaceAll(fields[4], `\040`, " ")
		if (p == mount || strings.HasPrefix(p, strings.TrimSuffix(mount, "/")+"/")) && len(mount) >= len(best) {
			best, opts = mount, fields[5]
		}
	}
	return opts
}

func loadAverage() float64 {
	if data, err := os.ReadFile("/proc/loadavg"); err == nil {
		if f := strings.Fields(string(data)); len(f) > 0 {
			v, _ := strconv.ParseFloat(f[0], 64)
			return v
		}
	}
	if out, err := exec.Command("/usr/sbin/sysctl", "-n", "vm.loadavg").Output(); err == nil {
		if f := strings.Fields(strings.Trim(strings.TrimSpace(string(out)), "{}")); len(f) > 0 {
			v, _ := strconv.ParseFloat(f[0], 64)
			return v
		}
	}
	return -1
}

func memory() (total, available uint64, err error) {
	if f, err := os.Open("/proc/meminfo"); err == nil {
		defer f.Close()
		return parseMeminfo(f)
	}
	// macOS: total from sysctl; available = free + inactive + speculative pages.
	out, err := exec.Command("/usr/sbin/sysctl", "-n", "hw.memsize").Output()
	if err != nil {
		return 0, 0, fmt.Errorf("sysctl hw.memsize: %w", err)
	}
	if total, err = strconv.ParseUint(strings.TrimSpace(string(out)), 10, 64); err != nil {
		return 0, 0, fmt.Errorf("sysctl hw.memsize: %w", err)
	}
	if out, err = exec.Command("/usr/bin/vm_stat").Output(); err != nil {
		return 0, 0, fmt.Errorf("vm_stat: %w", err)
	}
	available, err = parseVMStat(string(out))
	return total, available, err
}

func parseMeminfo(r io.Reader) (total, available uint64, err error) {
	var seenTotal, seenAvail bool
	s := bufio.NewScanner(r)
	for s.Scan() {
		fields := strings.Fields(s.Text())
		if len(fields) < 2 {
			continue
		}
		kb, perr := strconv.ParseUint(fields[1], 10, 64)
		switch {
		case perr != nil:
		case fields[0] == "MemTotal:":
			total, seenTotal = kb<<10, true
		case fields[0] == "MemAvailable:":
			available, seenAvail = kb<<10, true
		}
	}
	if !seenTotal || !seenAvail {
		return 0, 0, errors.New("/proc/meminfo has no MemTotal or MemAvailable")
	}
	return total, available, s.Err()
}

func parseVMStat(out string) (available uint64, err error) {
	page, seen := uint64(4096), 0
	for _, line := range strings.Split(out, "\n") {
		if i := strings.Index(line, "page size of "); i >= 0 {
			if f := strings.Fields(line[i+len("page size of "):]); len(f) > 0 {
				if n, err := strconv.ParseUint(f[0], 10, 64); err == nil {
					page = n
				}
			}
		}
		k, v, ok := strings.Cut(line, ":")
		if !ok {
			continue
		}
		switch k {
		case "Pages free", "Pages inactive", "Pages speculative":
			n, err := strconv.ParseUint(strings.TrimSuffix(strings.TrimSpace(v), "."), 10, 64)
			if err != nil {
				return 0, fmt.Errorf("vm_stat %s: %w", k, err)
			}
			available += n * page
			seen++
		}
	}
	if seen == 0 {
		return 0, errors.New("vm_stat reported no free pages")
	}
	return available, nil
}
