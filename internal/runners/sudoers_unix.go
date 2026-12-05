//go:build linux || darwin

package runners

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
)

func sudoersPath() string { return "/etc/sudoers.d/github-runner-manager" }

// sudoersEscape quotes the characters sudoers gives meaning to in a command.
func sudoersEscape(s string) string {
	return strings.NewReplacer(`\`, `\\`, " ", `\ `, ",", `\,`, ":", `\:`, "=", `\=`).Replace(s)
}

// sudoersRules lets people granted a role run this program's helper, and
// nothing else, as root. They authenticate with their own password; the
// helper then enforces their role.
func sudoersRules(grants []AccessGrant, exe string) string {
	cmd := HelperCommand(exe, "*")
	for i, a := range cmd {
		if a != "*" {
			cmd[i] = sudoersEscape(a)
		}
	}
	var b strings.Builder
	seen := map[string]bool{}
	for _, g := range grants {
		if g.Role == RoleViewer {
			continue
		}
		who := "#" + g.ID
		if g.Kind == "group" {
			who = "%#" + g.ID
		}
		if !seen[who] {
			seen[who] = true
			fmt.Fprintf(&b, "%s ALL=(root) %s\n", who, strings.Join(cmd, " "))
		}
	}
	if b.Len() == 0 {
		return ""
	}
	return "# Managed by GitHub Runner Manager (ghrunner access). Lets people granted a role\n# authorize only its runner helper; the helper enforces the role.\n" + b.String()
}

func applySudoers(ctx context.Context, grants []AccessGrant) error {
	if _, err := os.Stat(filepath.Dir(sudoersPath())); err != nil {
		return nil // no sudoers.d: only administrators can authorize the helper
	}
	exe, err := os.Executable()
	if err == nil {
		exe, err = filepath.EvalSymlinks(exe)
	}
	if err != nil {
		return err
	}
	rules := sudoersRules(grants, exe)
	if rules == "" {
		if err := os.Remove(sudoersPath()); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return err
		}
		return nil
	}
	tmp, err := os.CreateTemp(filepath.Dir(sudoersPath()), ".github-runner-manager-")
	if err != nil {
		return err
	}
	defer os.Remove(tmp.Name())
	_, werr := tmp.WriteString(rules)
	if err := errors.Join(werr, tmp.Chmod(0o440), tmp.Close()); err != nil {
		return err
	}
	if out, err := command(ctx, "/usr/sbin/visudo", "-c", "-f", tmp.Name()); err != nil {
		return fmt.Errorf("the sudo rule for granted roles was rejected by visudo, nothing changed: %s", tail(out, 2))
	}
	return os.Rename(tmp.Name(), sudoersPath())
}
