package runners

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"reflect"
	"slices"

	"go.yaml.in/yaml/v3"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
)

// A fleet file declares the runners this computer should have: "defaults"
// is a template every entry starts from, each entry in "runners" overrides
// it. "url" may stand in for "target". With "prune", managed runners the file
// does not list are removed.
//
//	{"defaults": {"url": "https://github.com/acme", "labels": ["build"], "docker": true},
//	 "runners": [{"name": "build-01"}, {"name": "build-02", "labels": ["build", "gpu"]}],
//	 "prune": false}
type fleetFile struct {
	Defaults json.RawMessage   `json:"defaults"`
	Runners  []json.RawMessage `json:"runners"`
	Prune    bool              `json:"prune"`
}

type fleetEntry struct {
	Request
	URL string `json:"url,omitempty"`
}

// FleetChange is one step of a fleet plan.
type FleetChange struct {
	Runner  string   `json:"runner"`
	Action  string   `json:"action"` // add, reconfigure, unchanged, remove, conflict
	Detail  string   `json:"detail,omitempty"`
	Request *Request `json:"request,omitempty"`
}

func strictDecode(data []byte, v any) error {
	d := json.NewDecoder(bytes.NewReader(data))
	d.DisallowUnknownFields()
	if err := d.Decode(v); err != nil {
		return err
	}
	if d.More() {
		return errors.New("unexpected data after the JSON value")
	}
	return nil
}

// fleetJSON accepts JSON or YAML; YAML is turned into JSON so the same
// strict decoding (unknown fields refused) applies to both.
func fleetJSON(data []byte) ([]byte, error) {
	if trimmed := bytes.TrimSpace(data); len(trimmed) > 0 && trimmed[0] == '{' {
		return data, nil
	}
	var v any
	if err := yaml.Unmarshal(data, &v); err != nil {
		return nil, err
	}
	return json.Marshal(v)
}

// ParseFleet reads a fleet file (JSON or YAML) into complete, validated requests.
func ParseFleet(data []byte) ([]Request, bool, error) {
	data, err := fleetJSON(data)
	if err != nil {
		return nil, false, fmt.Errorf("fleet file: %w", err)
	}
	var f fleetFile
	if err := strictDecode(data, &f); err != nil {
		return nil, false, fmt.Errorf("fleet file: %w", err)
	}
	if len(f.Runners) == 0 || len(f.Runners) > 200 {
		return nil, false, errors.New("fleet file: list 1 to 200 runners")
	}
	var out []Request
	seen := map[string]bool{}
	for i, raw := range f.Runners {
		e := fleetEntry{Request: Request{StartAtBoot: true}}
		if len(f.Defaults) > 0 {
			if err := strictDecode(f.Defaults, &e); err != nil {
				return nil, false, fmt.Errorf("fleet defaults: %w", err)
			}
		}
		if err := strictDecode(raw, &e); err != nil {
			return nil, false, fmt.Errorf("fleet runner %d: %w", i+1, err)
		}
		if e.URL != "" {
			t, err := ParseTarget(e.URL)
			if err != nil {
				return nil, false, fmt.Errorf("fleet runner %d: %w", i+1, err)
			}
			e.Target = t
		}
		// A target object (as fleet export writes it) can name a legacy host too.
		if e.Target != (Target{}) {
			if err := e.Target.Supported(); err != nil {
				return nil, false, fmt.Errorf("fleet runner %d: %w", i+1, err)
			}
		}
		r := e.Request
		if r.User == "" {
			r.User, r.CreateUser = DefaultUser(r.Name), true
		}
		if r.JIT {
			r.StartAtBoot = false
		}
		if err := r.Validate(); err != nil {
			return nil, false, fmt.Errorf("fleet runner %q: %w", r.Name, err)
		}
		if seen[r.Name] {
			return nil, false, fmt.Errorf("fleet file lists %q twice", r.Name)
		}
		seen[r.Name] = true
		out = append(out, r)
	}
	return out, f.Prune, nil
}

// comparable drops differences that mean the same thing.
func comparable(r Request) Request {
	if r.Profile == Restricted {
		r.Profile = ""
	}
	if len(r.Labels) == 0 {
		r.Labels = nil
	}
	if len(r.Folders) == 0 {
		r.Folders = nil
	}
	if len(r.Env) == 0 {
		r.Env = nil
	}
	r.Adopt = "" // only matters the first time
	return r
}

// PlanFleet compares the file with the managed runners, changing nothing.
func PlanFleet(want []Request, prune bool, have []*Record) []FleetChange {
	byName := map[string]*Record{}
	for _, rec := range have {
		byName[rec.Request.Name] = rec
	}
	var out []FleetChange
	for i := range want {
		w := want[i]
		rec := byName[w.Name]
		switch {
		case rec == nil:
			out = append(out, FleetChange{Runner: w.Name, Action: "add", Detail: "set up on " + w.Target.URL(), Request: &w})
		case reflect.DeepEqual(comparable(rec.Request), comparable(w)):
			out = append(out, FleetChange{Runner: w.Name, Action: "unchanged"})
		case reflect.DeepEqual(comparable(withMutable(w, rec.Request)), comparable(rec.Request)):
			out = append(out, FleetChange{Runner: w.Name, Action: "reconfigure", Detail: "folders, Docker, start at boot, outbound, labels or group", Request: &w})
		default:
			out = append(out, FleetChange{Runner: w.Name, Action: "conflict", Detail: "the user, workspace, profile or registration settings differ; these need the runner set up again (remove it, or clone it under a new name)"})
		}
	}
	if prune {
		for _, rec := range have {
			if !slices.ContainsFunc(want, func(r Request) bool { return r.Name == rec.Request.Name }) {
				out = append(out, FleetChange{Runner: rec.Request.Name, Action: "remove", Detail: "not in the fleet file; unregisters it and removes what setup added"})
			}
		}
	}
	return out
}

// ApplyFleet carries out a plan. A plan with a conflict is refused before
// anything changes. Each step runs on its own; a failure is reported in its
// Detail and the rest still run. account returns a client for a GitHub host.
func ApplyFleet(ctx context.Context, plan []FleetChange, account func(context.Context, string) (*githubapi.Client, error), force bool, progress Progress) ([]FleetChange, error) {
	for _, c := range plan {
		if c.Action == "conflict" {
			return nil, fmt.Errorf("%s: %s; nothing was changed", c.Runner, c.Detail)
		}
	}
	out := make([]FleetChange, 0, len(plan))
	failed := 0
	for _, c := range plan {
		if c.Action == "unchanged" {
			out = append(out, c)
			continue
		}
		if ctx.Err() != nil {
			c.Detail, failed = "not started: cancelled", failed+1
			out = append(out, c)
			continue
		}
		err := applyChange(ctx, c, account, force, progress)
		if err != nil {
			c.Detail, failed = "failed: "+err.Error(), failed+1
		} else {
			c.Detail = "done"
		}
		c.Request = nil
		out = append(out, c)
	}
	if failed > 0 {
		return out, fmt.Errorf("%d of %d fleet changes failed", failed, len(plan))
	}
	return out, nil
}

func applyChange(ctx context.Context, c FleetChange, account func(context.Context, string) (*githubapi.Client, error), force bool, progress Progress) error {
	var t Target
	if c.Request != nil {
		t = c.Request.Target
	} else {
		rec, err := LoadRecord(c.Runner)
		if err != nil {
			return err
		}
		t = rec.Request.Target
	}
	client, err := account(ctx, firstSet(t.Host, "github.com"))
	if err != nil {
		return err
	}
	switch c.Action {
	case "add":
		_, err = Add(ctx, *c.Request, AccountToken(client, t, false), progress)
	case "reconfigure":
		_, err = ReconfigureRunner(ctx, client, *c.Request, force, progress)
	case "remove":
		_, err = Uninstall(ctx, c.Runner, RemoveOptions{Unregister: true, Force: force}, AccountToken(client, t, true), progress)
	default:
		err = errors.New("unknown fleet action " + c.Action)
	}
	return err
}

// ExportFleet writes the managed runners as a fleet file that plans as
// unchanged on this computer.
func ExportFleet(have []*Record) ([]byte, error) {
	f := struct {
		Runners []Request `json:"runners"`
	}{Runners: []Request{}}
	for _, rec := range have {
		r := rec.Request
		r.Adopt = ""
		f.Runners = append(f.Runners, r)
	}
	return json.MarshalIndent(f, "", "  ")
}
