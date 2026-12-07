package runners

import (
	"context"
	"encoding/json"
	"errors"
	"runtime"
	"strings"
	"testing"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
)

func TestFleetPlan(t *testing.T) {
	path := "/srv/w"
	if runtime.GOOS == "windows" {
		path = `C:\srv\w`
	}
	workspace, _ := json.Marshal(path)
	file := `{"defaults": {"url": "https://github.com/acme", "labels": ["build"], "docker": true},
	 "runners": [{"name": "b-01"}, {"name": "b-02", "labels": ["build", "gpu"]}, {"name": "b-03", "workspace": ` + string(workspace) + `}, {"name": "b-04"}],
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

func TestFleetYAMLAndExport(t *testing.T) {
	yamlFile := "defaults:\n  url: https://github.com/acme\n  labels: [build]\nrunners:\n  - name: y-01\n  - name: y-02\n    docker: true\n"
	want, _, err := ParseFleet([]byte(yamlFile))
	if err != nil || len(want) != 2 || !want[1].Docker || want[0].Labels[0] != "build" {
		t.Fatalf("yaml: %+v %v", want, err)
	}
	if _, _, err := ParseFleet([]byte("runners:\n  - name: y-01\n    url: https://github.com/acme\n    lables: [x]\n")); err == nil || !strings.Contains(err.Error(), "lables") {
		t.Fatalf("yaml typos are refused like JSON ones: %v", err)
	}
	have := []*Record{{Request: want[0]}, {Request: want[1]}}
	have[0].Request.Adopt = "/old/runner"
	data, err := ExportFleet(have)
	if err != nil {
		t.Fatal(err)
	}
	again, _, err := ParseFleet(data)
	if err != nil {
		t.Fatal(err)
	}
	for _, c := range PlanFleet(again, false, have) {
		if c.Action != "unchanged" {
			t.Fatalf("an export plans as unchanged: %+v", c)
		}
	}
}

func TestFleetRefusesEnterpriseTargets(t *testing.T) {
	for _, url := range []string{"https://ghe.example.com/acme/app", "https://octo.ghe.com/acme", "https://github.com/enterprises/acme"} {
		file := "runners:\n  - name: y-01\n    url: " + url + "\n"
		if _, _, err := ParseFleet([]byte(file)); err == nil || !strings.Contains(err.Error(), "migration") {
			t.Fatalf("%s: a fleet file must not add runners to an Enterprise target: %v", url, err)
		}
	}
	exported := `{"runners":[{"name":"y-01","target":{"host":"ghe.example.com","scope":"repo","name":"acme/app"}}]}`
	if _, _, err := ParseFleet([]byte(exported)); err == nil || !strings.Contains(err.Error(), "migration") {
		t.Fatalf("an exported Enterprise runner must not plan or apply: %v", err)
	}
}
