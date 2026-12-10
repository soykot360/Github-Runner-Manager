package main

import (
	"bufio"
	"bytes"
	"strings"
	"testing"

	"github.com/spf13/cobra"

	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

func TestDefaultWorkspace(t *testing.T) {
	for _, c := range []struct {
		name      string
		newUser   bool
		profile   string
		workspace string
		skip      bool
	}{
		{"new user, restricted", true, runners.Restricted, "", true},
		{"new user, profile left out (restricted)", true, "", "", true},
		{"existing user", false, runners.Restricted, "", false},
		{"standard profile", true, runners.Standard, "", false},
		{"unknown profile is left to validation", true, "sandbox", "", false},
		{"work folder given", true, runners.Restricted, "/srv/work", false},
		{"invalid work folder given is kept for validation", true, runners.Restricted, "../etc", false},
	} {
		note, skip := defaultWorkspace(c.newUser, c.profile, c.workspace, "r1")
		if skip != c.skip || (skip && !strings.Contains(note, runners.DefaultWorkspace("r1"))) || (!skip && note != "") {
			t.Errorf("%s: defaultWorkspace = %q, %v; want skip %v", c.name, note, skip, c.skip)
		}
	}
}

func TestAskUserSettingsWorkFolder(t *testing.T) {
	for _, c := range []struct {
		name, input, profile, flag, want string
		asked                            bool
	}{
		{"new user, restricted: default, not asked", "1\nghr-r1\n\n\nno\n\n", runners.Restricted, "", "", false},
		{"existing user: asked", "2\nci\n/srv/ci\n\n\nno\n\n", runners.Restricted, "", "/srv/ci", true},
		{"standard profile: asked", "1\nghr-r1\n/srv/std\n\n\nno\n\n", runners.Standard, "", "/srv/std", true},
		{"--workspace given: asked with it filled in", "1\nghr-r1\n\n\n\nno\n\n", runners.Restricted, "/srv/flag", "/srv/flag", true},
	} {
		cmd := &cobra.Command{}
		errOut := &bytes.Buffer{}
		cmd.SetErr(errOut)
		var createUser, existingUser, outbound string
		var reads, writes []string
		var docker bool
		workspace := c.flag
		err := askUserSettings(cmd, bufio.NewReader(strings.NewReader(c.input)), &createUser, &existingUser, &workspace, &reads, &writes, &docker, &outbound, c.profile, "r1")
		asked := strings.Contains(errOut.String(), "Work folder (empty")
		if err != nil || workspace != c.want || asked != c.asked {
			t.Errorf("%s: err %v, workspace %q (want %q), asked %v (want %v)\n%s", c.name, err, workspace, c.want, asked, c.asked, errOut)
		}
		if !c.asked && !strings.Contains(errOut.String(), "Work folder: "+runners.DefaultWorkspace("r1")) {
			t.Errorf("%s: the default work folder was not reported\n%s", c.name, errOut)
		}
	}
}
