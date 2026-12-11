package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/spf13/cobra"
	"github.com/spf13/pflag"

	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

const referenceHeader = `# CLI reference

<!-- Generated from the command tree by TestCLIReference in cmd/ghrunner/reference_test.go.
     Do not edit by hand: change the command, then run
     UPDATE_CLI_REFERENCE=1 go test ./cmd/ghrunner -run TestCLIReference -->

Every ` + "`ghrunner`" + ` command with its arguments, flags and examples, exactly as
` + "`ghrunner COMMAND --help`" + ` prints them. For step-by-step tasks, start with the
[user guide](README.md).

- Every command accepts ` + "`--account ID`" + ` to choose the saved account it uses on
  GitHub; without it the default account is used (` + "`ghrunner account list`" + `
  shows the IDs).
- Results are JSON on standard output. Errors go to standard error. Exit codes:
  0 done, 1 failed, 2 refused before anything changed, 3 stopped partway (run
  the same command again to continue).
- Flags that end in ` + "`-stdin`" + ` read a secret (token or passphrase) from a pipe;
  never put secrets on the command line.
- ` + "`/opt/github-runner-manager`" + ` is the runner data folder on Linux and macOS; on
  Windows it is ` + "`C:\\ProgramData\\github-runner-manager`" + `.
- SCOPE is ` + "`repo`" + ` (TARGET ` + "`OWNER/REPO`" + `) or ` + "`org`" + ` (TARGET ` + "`ORGANIZATION`" + `).

`

// TestCLIReference keeps docs/guide/cli-reference.md equal to the command tree,
// and makes every command describe itself in --help.
func TestCLIReference(t *testing.T) {
	t.Setenv("GHRUNNER_OAUTH_CLIENT_ID", "") // the browser sign-in command stays hidden, as in release builds
	root := command()
	root.InitDefaultCompletionCmd()
	var index, body strings.Builder
	var walk func(c *cobra.Command, depth int)
	walk = func(c *cobra.Command, depth int) {
		if c.Hidden || c.Name() == "help" {
			return
		}
		if c != root {
			if c.Short == "" {
				t.Errorf("%s: no Short description", c.CommandPath())
			}
			anchor := strings.ReplaceAll(c.CommandPath(), " ", "-")
			index.WriteString(strings.Repeat("  ", depth-1) + "- [`" + c.CommandPath() + "`](#" + anchor + "): " + c.Short + "\n")
			body.WriteString("## " + c.CommandPath() + "\n\n" + c.Short + "\n\n")
			if long := strings.TrimSpace(c.Long); long != "" && long != c.Short {
				body.WriteString("```text\n" + long + "\n```\n\n")
			}
			if c.Runnable() {
				body.WriteString("```text\n" + c.UseLine() + "\n```\n\n")
			}
			if c.Example != "" {
				body.WriteString("Examples:\n\n```sh\n" + strings.TrimSpace(c.Example) + "\n```\n\n")
			}
			flags := pflag.NewFlagSet(c.Name(), pflag.ContinueOnError)
			c.NonInheritedFlags().VisitAll(func(f *pflag.Flag) {
				if f.Name != "help" {
					flags.AddFlag(f)
				}
			})
			if flags.HasFlags() {
				body.WriteString("Flags:\n\n```text\n" + strings.TrimRight(flags.FlagUsages(), "\n") + "\n```\n\n")
			}
		}
		for _, sub := range c.Commands() {
			walk(sub, depth+1)
		}
	}
	walk(root, 0)
	// The only platform-dependent help text: Windows keeps runner data under ProgramData.
	commands := strings.ReplaceAll(index.String()+"\n"+strings.TrimRight(body.String(), "\n")+"\n", runners.Base, "/opt/github-runner-manager")
	got := referenceHeader + commands

	path := filepath.Join("..", "..", "docs", "guide", "cli-reference.md")
	if os.Getenv("UPDATE_CLI_REFERENCE") != "" {
		if err := os.WriteFile(path, []byte(got), 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	want, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if have := strings.ReplaceAll(string(want), "\r\n", "\n"); have != got {
		a, b := strings.Split(have, "\n"), strings.Split(got, "\n")
		i := 0
		for i < len(a) && i < len(b) && a[i] == b[i] {
			i++
		}
		line := func(l []string) string {
			if i < len(l) {
				return l[i]
			}
			return "(end of file)"
		}
		t.Fatalf("docs/guide/cli-reference.md is out of date at line %d:\n file: %q\n code: %q\nrun UPDATE_CLI_REFERENCE=1 go test ./cmd/ghrunner -run TestCLIReference", i+1, line(a), line(b))
	}
}
