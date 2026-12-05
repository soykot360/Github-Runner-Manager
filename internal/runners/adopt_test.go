//go:build linux || darwin

package runners

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestAdoptHandMadeRunner(t *testing.T) {
	setupBase(t)
	old := t.TempDir()
	settings := `{"agentId":7,"agentName":"legacy-01","poolName":"Default","gitHubUrl":"https://github.com/octo/repo","workFolder":"_work"}`
	_ = os.WriteFile(filepath.Join(old, ".runner"), []byte("\xef\xbb\xbf"+settings), 0o600)
	_ = os.WriteFile(filepath.Join(old, ".credentials"), []byte(`{"scheme":"OAuth"}`), 0o600)
	_ = os.WriteFile(filepath.Join(old, ".credentials_rsaparams"), []byte(`{"d":"secret"}`), 0o600)
	service := "actions.runner.octo-repo.legacy-01.service\n"
	if runtime.GOOS == "darwin" { // svc.sh records the LaunchAgent of the folder's owner
		home, _ := os.UserHomeDir()
		service = filepath.Join(home, "Library", "LaunchAgents", "actions.runner.octo-repo.legacy-01.plist")
	}
	_ = os.WriteFile(filepath.Join(old, ".service"), []byte(service), 0o600)

	req, err := AdoptRequest(old, []string{"gpu"})
	if err != nil || req.Name != "legacy-01" || req.Target.URL() != "https://github.com/octo/repo" || req.Group != "" {
		t.Fatalf("request from the folder: %+v %v", req, err)
	}
	h := newFake()
	rec, err := Install(context.Background(), h, req, "", os.Getuid(), nil)
	if err != nil {
		t.Fatal(err)
	}
	if !rec.Registered || len(h.registered) != 0 {
		t.Fatalf("adoption must not register again: registered=%v config runs=%d", rec.Registered, len(h.registered))
	}
	data, _ := os.ReadFile(filepath.Join(InstallDir(req.Name), ".runner"))
	var moved map[string]any
	if json.Unmarshal(data, &moved) != nil || moved["workFolder"] != req.WorkspaceFor() || moved["agentId"] != float64(7) {
		t.Fatalf("registration not moved or work folder not repointed: %s", data)
	}
	for _, f := range []string{".runner", ".credentials", ".credentials_rsaparams", ".service"} {
		if _, err := os.Lstat(filepath.Join(old, f)); err == nil {
			t.Fatalf("old %s left behind; the old folder could still run", f)
		}
	}
	if !strings.Contains(rec.step(StepRegister).Detail, "actions.runner.octo-repo.legacy-01") {
		t.Fatalf("old service not removed: %q", rec.step(StepRegister).Detail)
	}
}

func TestAdoptRefusesLinks(t *testing.T) {
	setupBase(t)
	old := t.TempDir()
	_ = os.WriteFile(filepath.Join(old, ".runner"), []byte(`{"agentName":"legacy-02","gitHubUrl":"https://github.com/octo/repo"}`), 0o600)
	_ = os.Symlink("/etc/passwd", filepath.Join(old, ".credentials"))
	_ = os.WriteFile(filepath.Join(old, ".credentials_rsaparams"), []byte(`{}`), 0o600)
	req, err := AdoptRequest(old, nil)
	if err != nil {
		t.Fatal(err)
	}
	rec, err := Install(context.Background(), newFake(), req, "", os.Getuid(), nil)
	if err == nil || rec.Registered || !strings.Contains(err.Error(), "not a regular file") {
		t.Fatalf("a linked credentials file must be refused: %v", err)
	}
}
