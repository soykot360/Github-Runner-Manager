package runners

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
)

func TestFleetPlan(t *testing.T) {
	file := `{"defaults": {"url": "https://github.com/acme", "labels": ["build"], "docker": true},
	 "runners": [{"name": "b-01"}, {"name": "b-02", "labels": ["build", "gpu"]}, {"name": "b-03", "workspace": "/srv/w"}, {"name": "b-04"}],
	 "prune": true}`
	want, prune, err := ParseFleet([]byte(file))
	if err != nil || !prune || len(want) != 4 {
		t.Fatal(want, err)
	}
	if want[0].Target.Scope != "org" || want[0].User != "ghr-b-01" || !want[0].CreateUser || !want[0].StartAtBoot || !want[0].Docker || want[1].Labels[1] != "gpu" {
		t.Fatalf("template and overrides: %+v", want[:2])
	}
	if want[0].Labels[0] != "build" || len(want[0].Labels) != 1 {
		t.Fatalf("an override must not leak into other entries: %v", want[0].Labels)
	}

	unchanged := want[0]
	changed := want[1]
	changed.Labels = []string{"build"}
	conflict := want[2]
	conflict.Workspace = ""
	conflict.Profile = Restricted
	gone := want[3]
	gone.Name = "old-01"
	have := []*Record{{Request: unchanged}, {Request: changed}, {Request: conflict}, {Request: gone}}
	have[0].Request.Profile = Restricted // same as ""

	got := map[string]string{}
	for _, c := range PlanFleet(want, prune, have) {
		got[c.Runner] = c.Action
	}
	exp := map[string]string{"b-01": "unchanged", "b-02": "reconfigure", "b-03": "conflict", "b-04": "add", "old-01": "remove"}
	for k, v := range exp {
		if got[k] != v {
			t.Errorf("%s: got %q want %q", k, got[k], v)
		}
	}

	for _, bad := range []string{
		`{"runners": [{"name": "a", "url": "https://github.com/acme", "lables": ["x"]}]}`,
		`{"runners": [{"name": "a", "url": "https://github.com/acme"}, {"name": "a", "url": "https://github.com/acme"}]}`,
		`{"runners": []}`,
		`{"runners": [{"name": "a", "url": "https://github.com/acme", "user": "root"}]}`,
	} {
		if _, _, err := ParseFleet([]byte(bad)); err == nil {
			t.Errorf("accepted %s", bad)
		} else if strings.Contains(bad, "lables") && !strings.Contains(err.Error(), "lables") {
			t.Errorf("typos are named: %v", err)
		}
	}
}

func TestApplyFleetRefusesConflicts(t *testing.T) {
	called := false
	account := func(context.Context, string) (*githubapi.Client, error) { called = true; return nil, errors.New("no") }
	plan := []FleetChange{{Runner: "a", Action: "add", Request: &Request{Name: "a"}}, {Runner: "b", Action: "conflict", Detail: "x"}}
	if _, err := ApplyFleet(context.Background(), plan, account, false, nil); err == nil || !strings.Contains(err.Error(), "nothing was changed") || called {
		t.Fatalf("a conflict stops the whole apply first: %v called=%v", err, called)
	}
	res, err := ApplyFleet(context.Background(), plan[:1], account, false, nil)
	if err == nil || len(res) != 1 || !strings.HasPrefix(res[0].Detail, "failed:") {
		t.Fatalf("failures are reported per step: %+v %v", res, err)
	}
}
