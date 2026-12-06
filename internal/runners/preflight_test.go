//go:build linux || darwin

package runners

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
)

func TestPreflightAndHealth(t *testing.T) {
	req := setupBase(t)
	real := dialTLS
	t.Cleanup(func() { dialTLS = real })
	dialTLS = func(_ context.Context, host string) error {
		if host == "ghcr.io" {
			return errors.New("blocked")
		}
		return nil
	}
	checks := Preflight(context.Background(), req)
	var names []string
	failed := map[string]bool{}
	for _, c := range checks {
		names = append(names, c.Name)
		failed[c.Name] = !c.OK
	}
	if !failed["GitHub ghcr.io"] || failed["GitHub api.github.com"] || !strings.Contains(strings.Join(names, ","), "Workspace disk") {
		t.Fatalf("checks: %+v", checks)
	}
	ghes := req
	ghes.Target.Host = "ghe.example.com"
	if hosts := githubHosts(ghes.Target); len(hosts) != 1 || hosts[0] != "ghe.example.com" {
		t.Fatalf("GHES runners talk to the server only: %v", hosts)
	}

	oldMemory := hostMemory
	t.Cleanup(func() { hostMemory = oldMemory })
	hostMemory = func() (uint64, uint64, error) { return 8 << 30, 4 << 30, nil }
	rec := &Record{Request: req, Installed: true}
	h := HostHealth([]Status{{Record: rec, Service: ServiceState{Running: false}}, {Record: &Record{Request: req, Installed: true}, Service: ServiceState{Running: true}, GitHub: &githubapi.Runner{Status: "offline"}}})
	var alerts []string
	for _, a := range h.Alerts {
		alerts = append(alerts, a.Name)
	}
	if !strings.Contains(strings.Join(alerts, ","), "Service stopped") || !strings.Contains(strings.Join(alerts, ","), "Offline on GitHub") || len(h.Disks) == 0 {
		t.Fatalf("alerts: %v disks: %v", alerts, h.Disks)
	}
}

// The host's own memory figures need /proc/meminfo or sysctl; -short skips
// this where a sandbox denies them. Unavailable values are covered by
// TestHostHealthMemoryUnavailable.
func TestHostMemorySmoke(t *testing.T) {
	if testing.Short() {
		t.Skip("reads the host's memory statistics")
	}
	total, avail, err := memory()
	if err != nil || total == 0 || avail == 0 || avail > total {
		t.Fatalf("memory: %d of %d: %v", avail, total, err)
	}
}
