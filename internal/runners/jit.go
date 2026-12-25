package runners

import (
	"context"
	"crypto/rand"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"runtime"
	"slices"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
)

// jitPoll is how often the supervisor checks whether the job finished.
var jitPoll = 10 * time.Second

// newJITClient is replaced in tests.
var newJITClient = func(token, host string) (jitAPI, error) { return githubapi.NewForHost(token, host) }

type jitAPI interface {
	GenerateJITConfig(ctx context.Context, scope, target, name string, groupID int64, labels []string, workFolder string) (githubapi.JITConfig, error)
	InspectRunner(ctx context.Context, scope, target, runnerID string) (githubapi.Runner, error)
	DeleteRunner(ctx context.Context, scope, target, runnerID string) error
	RunnerGroups(ctx context.Context, scope, target string) ([]githubapi.RunnerGroup, error)
}

// decodeJIT unpacks an encoded JIT configuration into the registration files
// it carries. Only the three known files are accepted.
func decodeJIT(encoded string) (map[string][]byte, error) {
	raw, err := base64.StdEncoding.DecodeString(encoded)
	if err != nil {
		return nil, errors.New("the JIT configuration is not valid")
	}
	defer clear(raw)
	var entries map[string]string
	if err := json.Unmarshal(raw, &entries); err != nil {
		return nil, errors.New("the JIT configuration is not valid")
	}
	files := map[string][]byte{}
	for name, value := range entries {
		if !slices.Contains(registrationFiles, name) {
			return nil, fmt.Errorf("the JIT configuration holds an unexpected file %q", name)
		}
		if files[name], err = base64.StdEncoding.DecodeString(value); err != nil {
			return nil, errors.New("the JIT configuration is not valid")
		}
	}
	for _, name := range registrationFiles {
		if files[name] == nil {
			return nil, fmt.Errorf("the JIT configuration lacks %s", name)
		}
	}
	return files, nil
}

func jitLabels(custom []string) []string {
	osLabel := map[string]string{"linux": "Linux", "darwin": "macOS", "windows": "Windows"}[runtime.GOOS]
	arch := map[string]string{"amd64": "X64", "arm64": "ARM64", "arm": "ARM"}[runtime.GOARCH]
	return append([]string{"self-hosted", osLabel, arch}, custom...)
}

func jitGroup(ctx context.Context, c jitAPI, t Target, group string) (int64, error) {
	if t.Scope == "repo" {
		return 1, nil
	}
	groups, err := c.RunnerGroups(ctx, t.Scope, t.Name)
	if err != nil {
		return 0, err
	}
	for _, g := range groups {
		if g.Name == group || (group == "" && g.Name == "Default") {
			return g.ID, nil
		}
	}
	return 0, fmt.Errorf("%s has no runner group named %q", t.URL(), group)
}

// Supervise runs a JIT runner: for each job it registers a single-use runner
// on GitHub, places its registration in the managed install, starts the
// sandboxed service and waits until GitHub has removed the runner after its
// job. jobs <= 0 means until cancelled. Cancelling stops the service and
// removes a runner that has not taken a job. token stays in this process.
func Supervise(ctx context.Context, h Host, name, token string, jobs int, owner int, force bool, progress Progress) (*Record, error) {
	rec, acct, unlock, err := lifecycleStart(ctx, h, name, owner, force, "supervising starts and stops its service")
	if err != nil {
		return nil, err
	}
	defer unlock()
	if !rec.Request.JIT {
		return rec, errors.New(name + " is not a JIT runner; set one up with runner add --jit")
	}
	t := rec.Request.Target
	if err := t.Supported(); err != nil {
		return rec, err
	}
	c, err := newJITClient(token, t.Host)
	if err != nil {
		return rec, err
	}
	group, err := jitGroup(ctx, c, t, rec.Request.Group)
	if err != nil {
		return rec, err
	}
	service := ServiceName(name)
	for done := 0; jobs <= 0 || done < jobs; done++ {
		suffix := make([]byte, 3)
		_, _ = rand.Read(suffix)
		jitName := fmt.Sprintf("%.40s-%s", name, hex.EncodeToString(suffix))
		cfg, err := c.GenerateJITConfig(ctx, t.Scope, t.Name, jitName, group, jitLabels(rec.Request.Labels), rec.Request.WorkspaceFor())
		if err != nil {
			return rec, fmt.Errorf("registering a JIT runner: %w", err)
		}
		id := RemoteID(&cfg.Runner)
		files, err := decodeJIT(cfg.Encoded)
		if err == nil {
			files[".credentials_rsaparams"], err = protectRunnerKey(files[".credentials_rsaparams"])
		}
		if err == nil {
			err = placeRegistration(rec, acct, files)
		}
		if err == nil {
			err = h.ControlService(service, "start")
		}
		if err != nil {
			removeRegistration(name)
			return rec, errors.Join(err, c.DeleteRunner(context.Background(), t.Scope, t.Name, id))
		}
		note(progress, "jit", fmt.Sprintf("Waiting for job %d as %s", done+1, jitName))
		if err := waitForJob(ctx, h, c, t, service, id); err != nil {
			_ = h.ControlService(service, "stop")
			removeRegistration(name)
			// Deleting fails while a job runs; that job then ends with the stop.
			_ = c.DeleteRunner(context.Background(), t.Scope, t.Name, id)
			return rec, err
		}
		_ = h.ControlService(service, "stop")
		removeRegistration(name)
		note(progress, "jit", fmt.Sprintf("Job %d finished; %s was removed from GitHub", done+1, jitName))
	}
	return rec, nil
}

// waitForJob returns once GitHub no longer has the runner: an ephemeral
// runner is removed right after its job. A service that stops while the
// runner is still registered and idle failed to start.
func waitForJob(ctx context.Context, h Host, c jitAPI, t Target, service, id string) error {
	tick := time.NewTicker(jitPoll)
	defer tick.Stop()
	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-tick.C:
		}
		r, err := c.InspectRunner(ctx, t.Scope, t.Name, id)
		var apiErr *githubapi.AccessError
		if errors.As(err, &apiErr) && apiErr.HTTP == 404 {
			return nil
		}
		if err != nil {
			continue // transient; keep waiting
		}
		if st, err := h.ServiceState(service); err == nil && !st.Running && !r.Busy {
			return errors.New("the runner stopped without taking a job; check runner logs")
		}
	}
}
