package main

import (
	"bytes"
	"strings"
	"testing"

	"github.com/spf13/cobra"
)

func TestEveryChangeHasADryRun(t *testing.T) {
	root := command()
	found := map[string]bool{}
	var walk func(c *cobra.Command)
	walk = func(c *cobra.Command) {
		if plainDryRun[c.CommandPath()] {
			found[c.CommandPath()] = c.Flags().Lookup("dry-run") != nil
		}
		for _, s := range c.Commands() {
			walk(s)
		}
	}
	walk(root)
	for path := range plainDryRun {
		if !found[path] {
			t.Errorf("%s: missing, renamed, or without --dry-run", path)
		}
	}

	var out bytes.Buffer
	root.SetOut(&out)
	root.SetArgs([]string{"workflow", "dispatch", "acme/app", "build.yml", "--input", "target=prod", "--dry-run"})
	if err := root.Execute(); err != nil || !strings.Contains(out.String(), "nothing was changed or sent") || !strings.Contains(out.String(), "target=prod") {
		t.Fatalf("dry run: %v\n%s", err, out.String())
	}
}
