package desktopbackend

import (
	"errors"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
)

// SSHComputers lists the computers named in this person's SSH configuration.
// Only names are returned: addresses, keys and options stay with ssh.
func (c *Console) SSHComputers() ([]string, error) {
	home, err := os.UserHomeDir()
	if err != nil {
		return nil, err
	}
	dir := filepath.Join(home, ".ssh")
	names := []string{}
	if err := sshHosts(dir, filepath.Join(dir, "config"), 0, &names); err != nil && !errors.Is(err, os.ErrNotExist) {
		return nil, err
	}
	return names, nil
}

// sshHosts adds the Host names of one configuration file and of those it
// includes. Patterns name no single computer, and "User git" is a Git service.
func sshHosts(dir, path string, depth int, names *[]string) error {
	info, err := os.Stat(path)
	if err != nil {
		return err
	}
	if !info.Mode().IsRegular() {
		return nil
	}
	file, err := os.Open(path) // #nosec G304 -- the person's own SSH configuration and the files it includes.
	if err != nil {
		return err
	}
	defer file.Close()
	data, err := io.ReadAll(io.LimitReader(file, 1<<20))
	if err != nil {
		return err
	}
	var block []string
	same := false // a fixed HostName: every name in the block is one computer
	flush := func() {
		for _, name := range block {
			if !validComputer(name) {
				continue
			}
			if !slices.Contains(*names, name) {
				*names = append(*names, name)
			}
			if same {
				break
			}
		}
		block, same = nil, false
	}
	for line := range strings.Lines(string(data)) {
		line = strings.TrimSpace(line)
		end := strings.IndexAny(line, " \t=")
		if end < 0 || line[0] == '#' {
			continue
		}
		values := strings.Fields(strings.TrimLeft(line[end:], " \t="))
		for i, value := range values {
			if strings.HasPrefix(value, "#") {
				values = values[:i]
				break
			}
			values[i] = strings.Trim(value, `"`)
		}
		switch strings.ToLower(line[:end]) {
		case "host":
			flush()
			block = values
		case "match":
			flush()
		case "user":
			if len(values) == 1 && values[0] == "git" {
				block = nil
			}
		case "hostname":
			same = len(values) == 1 && !strings.Contains(values[0], "%")
		case "include":
			if depth == 16 { // the limit ssh has
				continue
			}
			for _, pattern := range values {
				if rest, ok := strings.CutPrefix(pattern, "~/"); ok {
					pattern = filepath.Join(filepath.Dir(dir), rest)
				} else if !filepath.IsAbs(pattern) {
					pattern = filepath.Join(dir, pattern)
				}
				files, _ := filepath.Glob(pattern)
				for _, included := range files {
					_ = sshHosts(dir, included, depth+1, names) // ssh also goes on without a file it cannot read
				}
			}
		}
	}
	flush()
	return nil
}
