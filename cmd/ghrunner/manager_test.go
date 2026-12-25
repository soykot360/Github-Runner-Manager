package main

import (
	"bufio"
	"bytes"
	"context"
	"errors"
	"io"
	"os"
	"strings"
	"testing"

	"github.com/spf13/cobra"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

type call struct {
	args  string
	stdin string
}

// fakeManager answers commands from replies (matched by prefix) and records them.
func fakeManager(input string, replies map[string]string) (*manager, *[]call, *bytes.Buffer) {
	var calls []call
	out := &bytes.Buffer{}
	m := &manager{in: bufio.NewReader(strings.NewReader(input)), out: out}
	m.run = func(_ context.Context, args []string, stdin io.Reader, stdout io.Writer) error {
		in, _ := io.ReadAll(stdin)
		line := strings.Join(args, " ")
		calls = append(calls, call{line, string(in)})
		best := ""
		for prefix := range replies {
			if strings.HasPrefix(line, prefix) && len(prefix) > len(best) {
				best = prefix
			}
		}
		if best == "" {
			return errors.New("unexpected command: " + line)
		}
		_, err := io.WriteString(stdout, replies[best])
		return err
	}
	return m, &calls, out
}

func lines(answers ...string) string { return strings.Join(answers, "\n") + "\n" }

const quietReview = `{"supported":true,"review":[{"title":"Runner","detail":"r1"}]}`

func TestManagerAddsWithATokenAskedAfterTheReview(t *testing.T) {
	m, calls, out := fakeManager(lines(
		"https://github.com/acme/app", // URL (no account: token path)
		"r1", "",                      // name, labels
		"", "", "", // boot, ephemeral, auto-update
		"1", "", "1", // new user, its name, restricted: the default work folder, not asked
		"", "1", "", // folders done, no Docker, any outbound
		"y", "TOKEN123", // agree, then the token
	), map[string]string{"runner add": quietReview})
	if err := m.addRunner(""); err != nil {
		t.Fatalf("add: %v\n%s", err, out)
	}
	want := []call{
		{"runner add --url https://github.com/acme/app --name r1 --profile restricted --registration-token-stdin --dry-run", ""},
		{"runner add --url https://github.com/acme/app --name r1 --profile restricted --registration-token-stdin --yes", "TOKEN123\n"},
	}
	if len(*calls) != 2 || (*calls)[0] != want[0] || (*calls)[1] != want[1] {
		t.Fatalf("calls:\n%q\nwant\n%q", *calls, want)
	}
	if strings.Contains(out.String(), "TOKEN123") {
		t.Fatal("the token was printed")
	}
	if !strings.Contains(out.String(), "Work folder: "+runners.DefaultWorkspace("r1")) || strings.Contains(out.String(), "Work folder (empty") {
		t.Fatalf("a new user with the restricted profile must get the default work folder without the question:\n%s", out)
	}
}

func TestManagerAsksForAWorkFolderOutsideTheDefaults(t *testing.T) {
	m, calls, out := fakeManager(lines(
		"https://github.com/acme/app",
		"r1", "",
		"", "", "",
		"2", "ci", "2", "/srv/ci-work", // existing user, standard profile, then the work folder is asked
		"", "1", "",
		"n",
	), map[string]string{"runner add": quietReview})
	if err := m.addRunner(""); err != nil {
		t.Fatalf("add: %v\n%s", err, out)
	}
	if len(*calls) != 1 || !strings.Contains((*calls)[0].args, "--workspace /srv/ci-work") || !strings.Contains(out.String(), "Work folder (empty") {
		t.Fatalf("calls %q\n%s", *calls, out)
	}
}

func TestManagerDecliningChangesNothing(t *testing.T) {
	m, calls, out := fakeManager(lines("n"), map[string]string{"runner stop": quietReview})
	if err := m.apply("runner stop", []string{"r1"}, change{canSkip: true}); err != nil {
		t.Fatal(err)
	}
	if len(*calls) != 1 || !strings.HasSuffix((*calls)[0].args, "--dry-run") || !strings.Contains(out.String(), "Nothing was changed") {
		t.Fatalf("calls %q\n%s", *calls, out)
	}
}

func TestManagerRemovalWithBusyRunnerNeedsConsentForForce(t *testing.T) {
	busy := `{"supported":true,"review":[{"title":"Running job","detail":"A job is running now","risk":"Applying cancels the job unless you wait; applying now needs --force"}]}`
	status := runners.Status{Record: &runners.Record{Request: runners.Request{Name: "r1", Target: runners.Target{Host: "github.com", Scope: "repo", Name: "acme/app"}}, Registered: true}}
	m, calls, out := fakeManager(lines("", "y", "y"), map[string]string{"runner remove": busy})
	m.account = "acc1"
	if err := m.remove(status); err != nil {
		t.Fatalf("remove: %v\n%s", err, out)
	}
	last := (*calls)[len(*calls)-1].args
	if last != "runner remove --account acc1 r1 --unregister --force --yes" {
		t.Fatalf("ran %q\n%s", last, out)
	}

	// Without consent the job is left alone and nothing runs.
	m, calls, _ = fakeManager(lines("n", "n"), map[string]string{"runner remove": busy})
	m.account = "acc1"
	if err := m.remove(status); err != nil || len(*calls) != 1 {
		t.Fatalf("err %v calls %q", err, *calls)
	}
}

func TestManagerRemovalTokenWithoutAccount(t *testing.T) {
	status := runners.Status{Record: &runners.Record{Request: runners.Request{Name: "r1", Target: runners.Target{Host: "github.com", Scope: "org", Name: "acme"}}, Registered: true}}
	m, calls, out := fakeManager(lines("y", "y", "RM-TOKEN"), map[string]string{"runner remove": quietReview})
	if err := m.remove(status); err != nil {
		t.Fatalf("remove: %v\n%s", err, out)
	}
	last := (*calls)[len(*calls)-1]
	if last.args != "runner remove r1 --unregister --removal-token-stdin --yes" || last.stdin != "RM-TOKEN\n" || strings.Contains(out.String(), "RM-TOKEN") {
		t.Fatalf("ran %+v\n%s", last, out)
	}
}

func TestManagerDeleteOnGitHubNamesWhatItDeletes(t *testing.T) {
	m, calls, out := fakeManager(lines("6", "y"), map[string]string{"runner delete-remote": `{"command":"ghrunner runner delete-remote","arguments":[],"options":{},"result":"dry run"}`})
	m.account = "acc1"
	if err := m.remoteRunner("repo", "acme/app", githubapi.Runner{ID: 42, Name: "r1", Status: "online"}); err != nil {
		t.Fatalf("%v\n%s", err, out)
	}
	if !strings.Contains(out.String(), "Deletes r1 (runner ID 42) from repository acme/app on GitHub") {
		t.Fatalf("sentence missing:\n%s", out)
	}
	if last := (*calls)[len(*calls)-1].args; last != "runner delete-remote --account acc1 repo acme/app 42" {
		t.Fatalf("ran %q", last)
	}
}

func TestManagerNavigation(t *testing.T) {
	items := []item{{label: "Runners on this computer"}, {label: "Accounts"}, {label: "Operations", why: "not here"}}
	filter := ""
	m, _, out := fakeManager(lines("/acc", "1"), nil)
	if i, err := m.choose("Home", items, &filter); err != nil || i != 1 {
		t.Fatalf("search then pick: %d %v", i, err)
	}
	filter = ""
	m, _, out = fakeManager(lines("3", "9", "b"), nil)
	if _, err := m.choose("Home", items, &filter); !errors.Is(err, errBack) || !strings.Contains(out.String(), "Unavailable: not here") || !strings.Contains(out.String(), "No such number") {
		t.Fatalf("%v\n%s", err, out)
	}
	m, _, _ = fakeManager("", nil) // Ctrl-D
	if _, err := m.choose("Home", items, &filter); !errors.Is(err, errQuit) {
		t.Fatalf("end of input: %v", err)
	}
	// :b inside a wizard step goes back one step; :c leaves the task.
	m, _, _ = fakeManager(lines("https://github.com/acme/app", ":b", "https://github.com/acme/other", ":c"), nil)
	if err := m.addRunner(""); !errors.Is(err, errCancel) {
		t.Fatalf("cancel: %v", err)
	}
}

func TestManagerNeedsATerminalAndARegularUser(t *testing.T) {
	root := command()
	root.SetArgs([]string{"manager"})
	root.SetIn(strings.NewReader(""))
	root.SetOut(io.Discard)
	root.SetErr(io.Discard)
	err := root.Execute()
	var coded *exitError
	if !errors.As(err, &coded) || coded.code != 2 || !strings.Contains(err.Error(), "interactive terminal") {
		t.Fatalf("got %v", err)
	}
}

// Every command is reachable from the manager or deliberately CLI-only; a
// new command fails here until it is placed. docs/runner-capabilities.md
// carries the same table for people.
var managerCoverage = map[string]string{
	"ghrunner completion bash": "cli", "ghrunner completion fish": "cli", "ghrunner completion powershell": "cli", "ghrunner completion zsh": "cli",
	"ghrunner helper":  "cli", // the privileged helper the CLI starts itself
	"ghrunner manager": "cli",
	"ghrunner setup":   "cli", // a printed guide; the manager's Accounts menu does the work
}

func TestEveryCommandIsInTheManagerOrCLIOnly(t *testing.T) {
	var source []byte
	for _, f := range []string{"manager.go", "manager_menus.go"} {
		b, err := os.ReadFile(f)
		if err != nil {
			t.Fatal(err)
		}
		source = append(source, b...)
	}
	var walk func(c *cobra.Command)
	walk = func(c *cobra.Command) {
		if c.Hidden || c.Name() == "help" {
			return
		}
		if c.HasSubCommands() {
			for _, s := range c.Commands() {
				walk(s)
			}
			if c.RunE == nil && c.Run == nil {
				return
			}
		}
		path := c.CommandPath()
		if managerCoverage[path] == "cli" {
			return
		}
		if !bytes.Contains(source, []byte(`"`+strings.TrimPrefix(path, "ghrunner ")+`"`)) {
			t.Errorf("%s: not in the manager and not listed as CLI-only", path)
		}
	}
	walk(command())
}

func TestManagerOffersForceWhenTheCommandRefusesABusyRunner(t *testing.T) {
	m, calls, out := fakeManager(lines("y", "n", "y"), map[string]string{"runner reconfigure": `{"current":{},"new":{}}`})
	run := m.run
	m.run = func(ctx context.Context, args []string, stdin io.Reader, stdout io.Writer) error {
		line := strings.Join(args, " ")
		if !strings.Contains(line, "--dry-run") && !strings.Contains(line, "--force") {
			*calls = append(*calls, call{line, ""})
			return errors.New("r1 is running a job and reconfiguring restarts it, which would cancel it; wait for the job to finish, or force it")
		}
		return run(ctx, args, stdin, stdout)
	}
	if err := m.apply("runner reconfigure", []string{"r1", "--labels", "x"}, change{canSkip: true}); err != nil {
		t.Fatalf("%v\n%s", err, out)
	}
	if last := (*calls)[len(*calls)-1].args; last != "runner reconfigure r1 --labels x --force" {
		t.Fatalf("ran %q\n%s", last, out)
	}
	// Waiting is offered first.
	m, calls, _ = fakeManager(lines("y", "y"), nil)
	m.run = func(_ context.Context, args []string, _ io.Reader, stdout io.Writer) error {
		line := strings.Join(args, " ")
		*calls = append(*calls, call{line, ""})
		if strings.Contains(line, "--dry-run") || strings.Contains(line, "--wait") {
			_, err := io.WriteString(stdout, `{"current":{},"new":{}}`)
			return err
		}
		return errors.New("busy; force it")
	}
	if err := m.apply("runner reconfigure", []string{"r1"}, change{canSkip: true}); err != nil || (*calls)[len(*calls)-1].args != "runner reconfigure r1 --wait" {
		t.Fatalf("waiting: %v, ran %v", err, *calls)
	}
	// Declining leaves the refusal in place.
	m, _, _ = fakeManager(lines("y", "n", "n"), nil)
	m.run = func(_ context.Context, args []string, _ io.Reader, stdout io.Writer) error {
		if strings.Contains(strings.Join(args, " "), "--dry-run") {
			_, err := io.WriteString(stdout, `{"current":{},"new":{}}`)
			return err
		}
		return errors.New("busy; force it")
	}
	if err := m.apply("runner reconfigure", []string{"r1"}, change{canSkip: true}); err != nil {
		t.Fatalf("declined: %v", err)
	}
}

// A removal that fails offers to go on without the failed steps.
func TestManagerOffersToForceAFailedRemoval(t *testing.T) {
	m, _, out := fakeManager(lines("n", "y", "y"), nil)
	var ran []string
	m.run = func(_ context.Context, args []string, _ io.Reader, stdout io.Writer) error {
		line := strings.Join(args, " ")
		ran = append(ran, line)
		if strings.HasSuffix(line, "--dry-run") || strings.HasSuffix(line, "--force") {
			_, err := io.WriteString(stdout, quietReview)
			return err
		}
		return &exitError{exitIncomplete, errors.New("remove: folder access: setfacl failed")}
	}
	status := runners.Status{Record: &runners.Record{Request: runners.Request{Name: "r1", Target: runners.Target{Host: "github.com", Scope: "repo", Name: "acme/app"}}, Registered: true}}
	if err := m.remove(status); err != nil {
		t.Fatalf("remove: %v\n%s", err, out)
	}
	if want := []string{"runner remove r1 --dry-run", "runner remove r1 --yes", "runner remove r1 --yes --force"}; strings.Join(ran, "\n") != strings.Join(want, "\n") {
		t.Fatalf("ran %q\n%s", ran, out)
	}
}

func TestManagerRemovesARunnerWithADamagedRecord(t *testing.T) {
	m, calls, out := fakeManager(lines("y"), map[string]string{"runner remove": quietReview})
	if err := m.remove(runners.Status{Record: &runners.Record{Request: runners.Request{Name: "r1"}}, Problem: "damaged"}); err != nil {
		t.Fatalf("remove: %v\n%s", err, out)
	}
	if last := (*calls)[len(*calls)-1].args; last != "runner remove r1 --force --yes" {
		t.Fatalf("ran %q", last)
	}
}

func TestManagerRenamePastesBothTokens(t *testing.T) {
	m, calls, out := fakeManager(lines("y", "REG-TOKEN", "RM-TOKEN"), map[string]string{"runner rename": quietReview})
	req := runners.Request{Name: "r1", Target: runners.Target{Host: "github.com", Scope: "org", Name: "acme"}}
	if err := m.apply("runner rename", []string{"r1", "web"}, m.withTokens(req, true, true, change{canSkip: true})); err != nil {
		t.Fatalf("rename: %v\n%s", err, out)
	}
	last := (*calls)[len(*calls)-1]
	if last.args != "runner rename r1 web --yes --tokens-stdin" || last.stdin != "REG-TOKEN\nRM-TOKEN\n" || strings.Contains(out.String(), "-TOKEN") {
		t.Fatalf("ran %+v\n%s", last, out)
	}
}

func TestTokensFromStandardInput(t *testing.T) {
	target := runners.Target{Host: "github.com", Scope: "org", Name: "acme"}
	read := func(input string, registration, removal bool) (credentials, error) {
		cmd := &cobra.Command{}
		cmd.SetIn(strings.NewReader(input))
		return readCredentials(cmd, "", target, registration, removal, true)
	}
	if c, err := read("REG\nRM\n", true, true); err != nil || c.registration != "REG" || c.removal != "RM" {
		t.Fatalf("%+v %v", c, err)
	}
	if c, err := read("RM", false, true); err != nil || c.registration != "" || c.removal != "RM" {
		t.Fatalf("%+v %v", c, err)
	}
	if _, err := read("REG\n", true, true); err == nil {
		t.Fatal("a missing removal token was accepted")
	}
}
