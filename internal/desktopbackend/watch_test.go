package desktopbackend

import (
	"testing"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

func TestWatcherTellsOnceAboutRealProblems(t *testing.T) {
	health := func(running, boot bool, disk string) runners.Health {
		h := runners.Health{Runners: []runners.Status{{Record: &runners.Record{Request: runners.Request{Name: "build"}}, Service: runners.ServiceState{Installed: true, Running: running, StartAtBoot: boot}}}}
		if !running {
			h.Alerts = append(h.Alerts, runners.Check{Name: "Service stopped", Detail: "build is not running"})
		}
		if disk != "" {
			h.Alerts = append(h.Alerts, runners.Check{Name: "Low disk", Detail: disk + " GiB free at /srv"})
		}
		return h
	}
	var w watcher
	now := time.Now()
	stopped := false
	step := func(label string, h runners.Health, problems, fresh int) {
		t.Helper()
		now = now.Add(time.Minute)
		p, f := w.check(now, h, func(string) bool { return stopped })
		if len(p) != problems || len(f) != fresh {
			t.Fatalf("%s: problems %v, new %v", label, p, f)
		}
	}
	step("never ran and not meant to", health(false, false, ""), 0, 0)
	step("running", health(true, false, ""), 0, 0)
	step("a restart", health(false, false, ""), 1, 0)
	step("back", health(true, false, ""), 0, 0)
	step("stopped", health(false, false, ""), 1, 0)
	step("still stopped", health(false, false, ""), 1, 1)
	step("told already", health(false, false, ""), 1, 0)
	step("started", health(true, true, ""), 0, 0)
	step("stopped again", health(false, true, ""), 1, 0)
	step("is news", health(false, true, ""), 1, 1)
	stopped = true
	step("stopped by a person here", health(false, true, ""), 0, 0)
	step("low disk", health(true, true, "4.9"), 1, 0)
	step("low disk again, less free", health(true, true, "4.8"), 1, 1)
	step("just above", health(true, true, ""), 0, 0)
	step("just below", health(true, true, "4.9"), 1, 0)
	step("hovering", health(true, true, "4.9"), 1, 0)
	now = now.Add(remindAfter)
	step("a day later", health(true, true, "4.9"), 1, 1)
}
