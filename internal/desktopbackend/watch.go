package desktopbackend

import (
	"context"
	"errors"
	"strings"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/appupdate"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

// Background is what the Desktop does while its window is closed.
type Background struct {
	Notify  bool `json:"notify"`   // tell about new problems of this computer's runners
	AtLogin bool `json:"at_login"` // open in the background when the person signs in
}

// WithLogin adds the system's own setting for starting at login.
func WithLogin(c *Console, get func() (bool, error), set func(bool) error) *Console {
	c.atLogin, c.setAtLogin = get, set
	return c
}

func (c *Console) Background(ctx context.Context) (Background, error) {
	muted, err := appupdate.AlertsMuted(ctx)
	if err != nil || c.atLogin == nil {
		return Background{Notify: !muted}, err
	}
	on, err := c.atLogin()
	return Background{Notify: !muted, AtLogin: on}, err
}

func (c *Console) SetBackground(ctx context.Context, want Background) error {
	if err := appupdate.MuteAlerts(ctx, !want.Notify); err != nil {
		return err
	}
	if c.atLogin == nil {
		return errors.New("start at login is not available here")
	}
	if on, err := c.atLogin(); err != nil || on == want.AtLogin {
		return err
	}
	return c.setAtLogin(want.AtLogin)
}

// expectStopped remembers that a person stopped these runners here, which is
// not a problem to tell them about.
func (c *Console) expectStopped(action string, names ...string) {
	for _, n := range names {
		switch action {
		case "stop":
			c.stopped.Store(n, true)
		case "start", "restart", "repair":
			c.stopped.Delete(n)
		}
	}
}

// Watch checks this computer's runners until ctx ends. changed gets the
// current problems after every check, and notify each new one, once.
func Watch(ctx context.Context, c *Console, every time.Duration, changed func([]runners.Check), notify func(runners.Check)) {
	var w watcher
	for {
		if items, err := runners.Inventory(); err == nil {
			problems, fresh := w.check(time.Now(), runners.HostHealth(items), func(name string) bool { _, ok := c.stopped.Load(name); return ok })
			changed(problems)
			if muted, err := appupdate.AlertsMuted(ctx); err == nil && !muted {
				for _, p := range fresh {
					notify(p)
				}
			}
		}
		select {
		case <-ctx.Done():
			return
		case <-time.After(every):
		}
	}
}

const remindAfter = 24 * time.Hour

type watcher struct {
	ran  map[string]bool      // runners seen running
	last map[string]bool      // problems of the check before
	told map[string]time.Time // problems already told about
}

// check returns the problems now, and those to tell about: seen twice in a
// row, because an update or a restart also stops a runner for a moment.
func (w *watcher) check(now time.Time, h runners.Health, stopped func(string) bool) (problems, fresh []runners.Check) {
	if w.ran == nil {
		w.ran, w.told = map[string]bool{}, map[string]time.Time{}
	}
	meant := map[string]bool{}
	for _, s := range h.Runners {
		name := s.Record.Request.Name
		if s.Service.Running {
			w.ran[name] = true
		} else if stopped(name) || !w.ran[name] && !s.Service.StartAtBoot {
			meant[name] = true
		}
	}
	seen := map[string]bool{}
	for _, a := range h.Alerts {
		name, isStopped := strings.CutSuffix(a.Detail, " is not running")
		if isStopped && meant[name] {
			continue
		}
		problems = append(problems, a)
		key := a.Name + " " + a.Detail
		if a.Name == "Low disk" { // its detail starts with the free space, which changes all the time
			_, path, _ := strings.Cut(a.Detail, " free at ")
			key = a.Name + " " + path
		} else if a.Name == "Low memory" {
			key = a.Name
		}
		seen[key] = true
		if at, before := w.told[key]; w.last[key] && (!before || now.Sub(at) >= remindAfter) {
			w.told[key] = now
			fresh = append(fresh, a)
		}
	}
	for key := range w.told { // stopping again is news; hovering around a limit is not
		if !seen[key] && !strings.HasPrefix(key, "Low ") {
			delete(w.told, key)
		}
	}
	w.last = seen
	return problems, fresh
}
