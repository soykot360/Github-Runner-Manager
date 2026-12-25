package desktopbackend

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"strings"
	"testing"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
)

// TestMain lets the test binary stand in for ssh and the ghrunner behind it.
func TestMain(m *testing.M) {
	switch os.Getenv("GHRUNNER_TEST_REMOTE") {
	case "":
		os.Exit(m.Run())
	case "serve":
		fmt.Println("Welcome to build-host") // a shell greeting before the answer
		if err := ServeRemote(context.Background(), "cli", os.Stdin, os.Stdout); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
	case "null":
		fmt.Println(`{"done":true}`)
	case "hang":
		time.Sleep(time.Minute)
	case "missing":
		os.Exit(127)
	case "old":
		fmt.Fprintln(os.Stderr, `unknown command "remote" for "ghrunner"`)
		os.Exit(1)
	case "newer":
		fmt.Println(`{"done":true,"error":"install the same version on both"}`)
	case "progress":
		fmt.Println(`{"progress":{"runner":"build","step":{"name":"user","status":"done"}}}`)
		fmt.Println(`{"done":true,"error":"setup failed"}`)
	}
}

func fakeSSH(t *testing.T, mode string) {
	t.Helper()
	real := sshCommand
	t.Cleanup(func() { sshCommand = real })
	sshCommand = func(ctx context.Context, _, _ string) *exec.Cmd {
		cmd := exec.CommandContext(ctx, os.Args[0])
		cmd.Env = append(os.Environ(), "GHRUNNER_TEST_REMOTE="+mode)
		return cmd
	}
}

func TestCallsRunOnTheOtherComputer(t *testing.T) {
	fakeSSH(t, "serve")
	c := &Console{}
	var version string
	if err := c.callHost(context.Background(), "laptop", &version, "Version"); err != nil || version != c.Version() {
		t.Fatalf("version %q, %v", version, err)
	}
	got, err := c.OnComputer(context.Background(), "laptop", "RunnerDefaults", nil)
	if raw, _ := got.(json.RawMessage); err != nil || !strings.Contains(string(raw), `"runner_version":"`+runnerpkg.Version+`"`) {
		t.Fatalf("defaults %s, %v", got, err)
	}
	if _, err := c.OnComputer(context.Background(), "laptop", "PlanRunnerControl", []json.RawMessage{[]byte(`"../etc"`), []byte(`"stop"`)}); err == nil || !strings.Contains(err.Error(), "invalid runner name") {
		t.Fatalf("the other computer's error must come back: %v", err)
	}
	// Accounts, dialogs and settings are never answered for another computer.
	for _, method := range []string{"Accounts", "AddAccount", "RemoveAccount", "InstallUpdate", "ProfileBackup", "OnComputer", ""} {
		if _, err := c.OnComputer(context.Background(), "laptop", method, nil); err == nil {
			t.Errorf("%q was answered", method)
		}
	}
	for _, args := range [][]json.RawMessage{nil, {[]byte(`1`), []byte(`2`)}, {[]byte(`"a"`), []byte(`"b"`), []byte(`"c"`)}} {
		if _, err := c.OnComputer(context.Background(), "laptop", "PlanRunnerControl", args); err == nil {
			t.Errorf("%s was accepted", args)
		}
	}
}

func TestOnlyUpdatingWorksBetweenVersions(t *testing.T) {
	ask := func(method, args string) string {
		var out strings.Builder
		in := fmt.Sprintf(`{"v":%d,"method":%q,"args":%s}`+"\n", remoteProtocol+1, method, args)
		if err := ServeRemote(context.Background(), "cli", strings.NewReader(in), &out); err != nil {
			t.Fatal(err)
		}
		return out.String()
	}
	if got := ask("Version", "[]"); !strings.Contains(got, `"result"`) {
		t.Errorf("version: %s", got)
	}
	if got := ask("CheckAppUpdate", `["no-such-channel"]`); !strings.Contains(got, "stable or beta") {
		t.Errorf("update check: %s", got)
	}
	if got := ask("Inventory", "[]"); !strings.Contains(got, "update GitHub Runner Manager on both") {
		t.Errorf("inventory: %s", got)
	}
}

func TestADroppedConnectionDoesNotKillAChange(t *testing.T) {
	cmd := exec.Command(os.Args[0])
	cmd.Env = append(os.Environ(), "GHRUNNER_TEST_REMOTE=serve")
	stdin, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	if _, err := bufio.NewReader(stdout).ReadString('\n'); err != nil { // the greeting
		t.Fatal(err)
	}
	_ = stdout.Close()
	_, _ = fmt.Fprintf(stdin, `{"v":%d,"method":"Version","args":[]}`+"\n", remoteProtocol)
	_ = cmd.Wait()
	if code := cmd.ProcessState.ExitCode(); code != 1 { // 1: ServeRemote returned the write error; -1: killed
		t.Errorf("exit code %d (%v), want the process to handle the closed pipe", code, cmd.ProcessState)
	}
}

func TestIncompleteAnswersAreRefused(t *testing.T) {
	fakeSSH(t, "null")
	c := &Console{}
	raw := func(s string) json.RawMessage { return json.RawMessage(s) }
	for method, args := range map[string][]json.RawMessage{
		"RemoveRunner":      {raw(`"build"`), raw(`{"unregister":true}`), raw(`"account"`), raw(`""`)},
		"ReconfigureRunner": {raw(`{}`), raw(`"account"`), raw(`false`)},
	} {
		if _, err := c.OnComputer(context.Background(), "laptop", method, args); !errors.Is(err, errIncomplete) {
			t.Errorf("%s: %v", method, err)
		}
	}
}

func TestProgressReachesTheWindow(t *testing.T) {
	fakeSSH(t, "progress")
	var seen string
	c := &Console{emit: func(name string, data any) { seen = fmt.Sprintf("%s %s", name, data) }}
	err := c.callHost(context.Background(), "laptop", nil, "RepairRunner", "build", false)
	if err == nil || err.Error() != "setup failed" || !strings.Contains(seen, `runner:progress {"runner":"build"`) {
		t.Fatalf("%v, %q", err, seen)
	}
}

func TestConnectionFailuresAreExplained(t *testing.T) {
	c := &Console{}
	for mode, want := range map[string]string{"missing": "does not have GitHub Runner Manager", "old": "too old", "newer": "same version"} {
		fakeSSH(t, mode)
		if err := c.callHost(context.Background(), "laptop", nil, "Version"); err == nil || !strings.Contains(err.Error(), want) {
			t.Errorf("%s: %v", mode, err)
		}
	}
	for stderr, want := range map[string]string{
		"Host key verification failed.":                                                       "run ssh laptop once",
		"me@laptop: Permission denied (publickey).":                                           "refused the SSH sign-in",
		"ssh: Could not resolve hostname laptop: ...":                                         "Could not resolve",
		"@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\nHost key verification failed.": "host key of laptop changed",
	} {
		if err := connectionError("laptop", stderr, errors.New("exit status 255")); !strings.Contains(err.Error(), want) {
			t.Errorf("%q: %v", stderr, err)
		}
	}
}

func TestCancelEndsTheConnection(t *testing.T) {
	fakeSSH(t, "hang")
	ctx, cancel := context.WithTimeout(context.Background(), 300*time.Millisecond)
	defer cancel()
	start := time.Now()
	err := (&Console{}).callHost(ctx, "laptop", nil, "Version")
	if !errors.Is(err, context.DeadlineExceeded) || time.Since(start) > 20*time.Second {
		t.Fatalf("%v after %s", err, time.Since(start))
	}
}

func TestComputerAddress(t *testing.T) {
	for address, ok := range map[string]bool{
		"laptop": true, "me@10.0.0.5": true, "ssh://me@host.example:2222": true, "build-01.lan": true, "my_server": true,
		"": false, "-oProxyCommand=sh": false, "host;id": false, "a b": false, "me@-host": false, "$(id)": false, "host:22": false, "ssh://-x": false, "a\nb": false,
	} {
		if validComputer(address) != ok {
			t.Errorf("%q: want %v", address, ok)
		}
	}
	if err := (&Console{}).callHost(context.Background(), "-oProxyCommand=sh", nil, "Version"); err == nil {
		t.Error("an address ssh could read as an option was used")
	}
}

// Renaming and scaling another computer's runners is planned there.
func TestRenameAndScaleOnTheOtherComputer(t *testing.T) {
	fakeSSH(t, "serve")
	c := &Console{}
	str := func(s string) json.RawMessage { raw, _ := json.Marshal(s); return raw }
	for method, args := range map[string][]json.RawMessage{
		"PlanRunnerRename": {str("../etc"), str("web")},
		"PlanRunnerScale":  {str("../etc"), []byte("2")},
		"RenameRunner":     {str("../etc"), str("web"), str(""), str("REG"), str("RM"), []byte("false")},
	} {
		if _, err := c.OnComputer(context.Background(), "laptop", method, args); err == nil || !strings.Contains(err.Error(), "invalid runner name") {
			t.Errorf("%s: %v", method, err)
		}
	}
}

func TestWaitingOnTheOtherComputer(t *testing.T) {
	fakeSSH(t, "serve")
	wait := func(method string, args ...string) error {
		inner := []json.RawMessage{}
		for _, a := range args {
			inner = append(inner, json.RawMessage(a))
		}
		id, _ := json.Marshal("wait-1")
		name, _ := json.Marshal(method)
		list, _ := json.Marshal(inner)
		_, err := (&Console{}).OnComputer(context.Background(), "laptop", "WhenIdle", []json.RawMessage{id, name, list})
		return err
	}
	// The other computer unpacks the call and runs it: its own check answers.
	if err := wait("ControlRunner", `"../etc"`, `"stop"`, `false`); err == nil || strings.Contains(err.Error(), "invalid request") || strings.Contains(err.Error(), "SSH") {
		t.Fatalf("a waiting change did not reach the other computer: %v", err)
	}
	if err := wait("Accounts"); err == nil {
		t.Fatal("another computer was asked for accounts")
	}
}
