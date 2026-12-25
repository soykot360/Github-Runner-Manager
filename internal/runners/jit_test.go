//go:build linux || darwin

package runners

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
)

type fakeJIT struct {
	generated, deleted []string
	live               map[string]bool // runner ID -> still on GitHub
	config             func(name string) string
}

func encodeJIT(files map[string]string) string {
	m := map[string]string{}
	for k, v := range files {
		m[k] = base64.StdEncoding.EncodeToString([]byte(v))
	}
	data, _ := json.Marshal(m)
	return base64.StdEncoding.EncodeToString(data)
}

func (f *fakeJIT) GenerateJITConfig(_ context.Context, _, _, name string, group int64, labels []string, _ string) (githubapi.JITConfig, error) {
	if group != 1 || labels[0] != "self-hosted" {
		return githubapi.JITConfig{}, errors.New("bad request")
	}
	f.generated = append(f.generated, name)
	id := int64(len(f.generated))
	f.live[RemoteID(&githubapi.Runner{ID: id})] = true
	return githubapi.JITConfig{Runner: githubapi.Runner{ID: id, Name: name}, Encoded: f.config(name)}, nil
}

func (f *fakeJIT) InspectRunner(_ context.Context, _, _, id string) (githubapi.Runner, error) {
	if !f.live[id] {
		return githubapi.Runner{}, &githubapi.AccessError{HTTP: 404}
	}
	f.live[id] = false // the job runs and the ephemeral runner is removed
	return githubapi.Runner{Busy: true}, nil
}

func (f *fakeJIT) DeleteRunner(_ context.Context, _, _, id string) error {
	f.deleted = append(f.deleted, id)
	return nil
}

func (f *fakeJIT) RunnerGroups(context.Context, string, string) ([]githubapi.RunnerGroup, error) {
	return nil, nil
}

func TestSuperviseJIT(t *testing.T) {
	req := setupBase(t)
	req.JIT, req.StartAtBoot = true, false
	h := newFake()
	rec, err := Install(context.Background(), h, req, "", 0, nil)
	if err != nil || rec.Registered || len(h.registered) != 0 || h.service.Running {
		t.Fatalf("JIT setup must not register or leave the service running: %v %+v", err, h.service)
	}
	api := &fakeJIT{live: map[string]bool{}, config: func(name string) string {
		return encodeJIT(map[string]string{".runner": `{"agentName":"` + name + `","workFolder":"_work"}`, ".credentials": "{}", ".credentials_rsaparams": "{}"})
	}}
	realClient, realPoll := newJITClient, jitPoll
	newJITClient = func(string, string) (jitAPI, error) { return api, nil }
	jitPoll = time.Millisecond
	t.Cleanup(func() { newJITClient, jitPoll = realClient, realPoll })

	var notes []string
	rec, err = Supervise(context.Background(), h, req.Name, "tok", 2, 0, false, func(s Step) { notes = append(notes, s.Detail) })
	if err != nil {
		t.Fatal(err)
	}
	if len(api.generated) != 2 || !strings.HasPrefix(api.generated[0], req.Name+"-") || api.generated[0] == api.generated[1] {
		t.Fatalf("a fresh registration for each job: %v", api.generated)
	}
	if len(api.deleted) != 0 || h.service.Running {
		t.Fatalf("finished jobs need no deletion and the service stops: deleted=%v running=%v", api.deleted, h.service.Running)
	}
	if _, err := os.Stat(filepath.Join(InstallDir(req.Name), ".credentials")); !errors.Is(err, os.ErrNotExist) {
		t.Fatal("registration files must not outlive the job")
	}
	if !strings.Contains(strings.Join(notes, "\n"), "Job 2 finished") {
		t.Fatalf("progress: %v", notes)
	}

	// A configuration carrying anything but the registration files is refused.
	api.config = func(string) string { return encodeJIT(map[string]string{"../../evil": "x"}) }
	if _, err := Supervise(context.Background(), h, req.Name, "tok", 1, 0, false, nil); err == nil || !strings.Contains(err.Error(), "unexpected file") {
		t.Fatalf("unexpected files must be refused: %v", err)
	}
	if len(api.deleted) != 1 {
		t.Fatalf("the unused registration must be removed: %v", api.deleted)
	}

	// Cancelling while waiting stops the service and removes the runner.
	api.config = func(name string) string {
		return encodeJIT(map[string]string{".runner": `{}`, ".credentials": "{}", ".credentials_rsaparams": "{}"})
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := Supervise(ctx, h, req.Name, "tok", 1, 0, false, nil); err == nil {
		t.Fatal("cancelled supervision must report it")
	}
	if len(api.deleted) != 2 || h.service.Running {
		t.Fatalf("cancel cleanup: deleted=%v running=%v", api.deleted, h.service.Running)
	}
}
