package desktopbackend

import (
	"os"
	"path/filepath"
	"slices"
	"testing"
)

func TestSSHComputers(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("USERPROFILE", home)
	c := &Console{}
	if got, err := c.SSHComputers(); err != nil || len(got) != 0 {
		t.Fatalf("without a configuration: %v %v", got, err)
	}
	for path, text := range map[string]string{
		"config": "Include conf.d/* ~/.ssh/config missing\r\n# Host commented\nHost laptop laptop.lan 10.0.0.2 # note\n  HostName 10.0.0.2\nHost my_server web\n  HostName %h.lan\n" +
			"Host github.com\n\tUser git\nHOST=\"sun\"\nHost * !bad web-? -oProxyCommand=x laptop\nMatch host other\n  User git\nHost last",
		"conf.d/work": "host build\n  User deploy\n",
	} {
		file := filepath.Join(home, ".ssh", filepath.FromSlash(path))
		if err := os.MkdirAll(filepath.Dir(file), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(file, []byte(text), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	got, err := c.SSHComputers()
	slices.Sort(got)
	if want := []string{"build", "laptop", "last", "my_server", "sun", "web"}; err != nil || !slices.Equal(got, want) {
		t.Fatalf("got %v %v, want %v", got, err, want)
	}
}
