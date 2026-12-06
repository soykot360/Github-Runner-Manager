package runners

import (
	"context"
	"crypto/tls"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"strings"
	"time"
)

// Check is one preflight or health finding.
type Check struct {
	Name   string `json:"name"`
	OK     bool   `json:"ok"`
	Detail string `json:"detail"`
}

const (
	minFreeBytes  = 10 << 30 // runner files, work folder and a few toolchains
	lowFreeBytes  = 5 << 30
	lowFreeFactor = 0.10
)

// githubHosts are the hosts a runner talks to, per GitHub's self-hosted
// runner communication requirements. GHES runners talk to the server only.
func githubHosts(t Target) []string {
	if t.Host != "" && t.Host != "github.com" && !strings.HasSuffix(t.Host, ".ghe.com") {
		return []string{t.Host}
	}
	if strings.HasSuffix(t.Host, ".ghe.com") {
		return []string{t.Host, "api." + t.Host}
	}
	return []string{"github.com", "api.github.com", "codeload.github.com", "pipelines.actions.githubusercontent.com",
		"results-receiver.actions.githubusercontent.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com",
		"pkg.actions.githubusercontent.com", "ghcr.io"}
}

// dialTLS is replaced in tests.
var dialTLS = func(ctx context.Context, host string) error {
	d := tls.Dialer{NetDialer: &net.Dialer{Timeout: 10 * time.Second}, Config: &tls.Config{MinVersion: tls.VersionTLS12, ServerName: host}}
	conn, err := d.DialContext(ctx, "tcp", net.JoinHostPort(host, "443"))
	if err == nil {
		_ = conn.Close()
	}
	return err
}

// Preflight checks this computer before a runner is set up: disk space for
// the runner and its workspace, a workspace mount that allows programs to
// run, HTTPS to every GitHub host the runner needs, and dependencies.
func Preflight(ctx context.Context, req Request) []Check {
	var out []Check
	paths := map[string]string{"Runner files": Base, "Workspace": req.WorkspaceFor()}
	for _, label := range []string{"Runner files", "Workspace"} {
		p := existingParent(paths[label])
		free, total, err := diskSpace(p)
		switch {
		case err != nil:
			out = append(out, Check{label + " disk", false, err.Error()})
		default:
			out = append(out, Check{label + " disk", free >= minFreeBytes, fmt.Sprintf("%s free of %s at %s (10 GiB recommended)", gib(free), gib(total), p)})
		}
		if label == "Workspace" {
			if opts := mountOptions(p); strings.Contains(","+opts+",", ",noexec,") {
				out = append(out, Check{"Workspace mount", false, p + " is mounted noexec; jobs could not run their tools there"})
			} else if opts != "" {
				out = append(out, Check{"Workspace mount", true, "mounted " + opts})
			}
		}
	}
	for _, host := range githubHosts(req.Target) {
		c, cancel := context.WithTimeout(ctx, 12*time.Second)
		err := dialTLS(c, host)
		cancel()
		detail := "HTTPS reachable"
		if err != nil {
			detail = "not reachable over HTTPS: " + err.Error()
		}
		out = append(out, Check{"GitHub " + host, err == nil, detail})
	}
	if missing, err := NativeHost().MissingDependencies(&req); err != nil {
		out = append(out, Check{"Dependencies", false, err.Error()})
	} else if len(missing) > 0 {
		out = append(out, Check{"Dependencies", false, "setup installs: " + strings.Join(missing, ", ")})
	} else {
		out = append(out, Check{"Dependencies", true, "all present"})
	}
	return out
}

func existingParent(p string) string {
	for p != "" {
		if _, err := os.Stat(p); err == nil {
			return p
		}
		parent := filepath.Dir(p)
		if parent == p {
			break
		}
		p = parent
	}
	return p
}

func gib(b uint64) string { return fmt.Sprintf("%.1f GiB", float64(b)/(1<<30)) }

// Health is the state of this computer and its runners.
type Health struct {
	Time   time.Time `json:"time"`
	Memory struct {
		Total       uint64 `json:"total_bytes"`
		Available   uint64 `json:"available_bytes"`
		Unavailable string `json:"unavailable,omitempty"` // why the totals are unknown; both are then 0
	} `json:"memory"`
	Load    float64  `json:"load_1m"` // -1 where the OS does not report it
	CPUs    int      `json:"cpus"`
	Disks   []Disk   `json:"disks"`
	Runners []Status `json:"runners"`
	Alerts  []Check  `json:"alerts"`
}

type Disk struct {
	Path  string `json:"path"`
	Free  uint64 `json:"free_bytes"`
	Total uint64 `json:"total_bytes"`
}

// hostMemory is replaced in tests.
var hostMemory = memory

// HostHealth gathers health and raises alerts: stopped services, low disk,
// low memory, a runner GitHub reports offline (when items carry GitHub state).
func HostHealth(items []Status) Health {
	h := Health{Time: time.Now().UTC(), Runners: items, Load: loadAverage(), CPUs: numCPU()}
	switch total, avail, err := hostMemory(); {
	case err != nil:
		h.Memory.Unavailable = "the system did not report memory: " + err.Error()
	case total == 0 || avail > total:
		h.Memory.Unavailable = fmt.Sprintf("the system reported %d bytes available of %d", avail, total)
	default:
		h.Memory.Total, h.Memory.Available = total, avail
	}
	seen := map[string]bool{}
	paths := []string{Base}
	for _, s := range items {
		paths = append(paths, s.Record.Request.WorkspaceFor())
	}
	for _, p := range paths {
		p = existingParent(p)
		free, total, err := diskSpace(p)
		if err != nil || seen[fmt.Sprint(total, free)] {
			continue
		}
		seen[fmt.Sprint(total, free)] = true
		h.Disks = append(h.Disks, Disk{Path: p, Free: free, Total: total})
		if free < lowFreeBytes || float64(free) < lowFreeFactor*float64(total) {
			h.Alerts = append(h.Alerts, Check{"Low disk", false, fmt.Sprintf("%s free at %s", gib(free), p)})
		}
	}
	if h.Memory.Unavailable == "" && float64(h.Memory.Available) < 0.05*float64(h.Memory.Total) {
		h.Alerts = append(h.Alerts, Check{"Low memory", false, fmt.Sprintf("%s available of %s", gib(h.Memory.Available), gib(h.Memory.Total))})
	}
	for _, s := range items {
		name := s.Record.Request.Name
		switch {
		case s.Record.Installed && !s.Record.Request.JIT && !s.Service.Running:
			h.Alerts = append(h.Alerts, Check{"Service stopped", false, name + " is not running"})
		case s.GitHub != nil && s.GitHub.Status == "offline" && !s.Record.Request.JIT:
			h.Alerts = append(h.Alerts, Check{"Offline on GitHub", false, name + " is running here but GitHub reports it offline"})
		}
		if s.Problem != "" {
			h.Alerts = append(h.Alerts, Check{"Problem", false, name + ": " + s.Problem})
		}
	}
	if h.Alerts == nil {
		h.Alerts = []Check{}
	}
	return h
}
