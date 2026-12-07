package runners

import (
	"fmt"
	"runtime"
	"strings"
	"testing"
)

func TestParseTarget(t *testing.T) {
	good := map[string]Target{
		"https://github.com/octo/app":      {"github.com", "repo", "octo/app"},
		"https://github.com/octo/app.git/": {"github.com", "repo", "octo/app"},
		"https://www.github.com/octo":      {"github.com", "org", "octo"},
	}
	for raw, want := range good {
		got, err := ParseTarget(raw)
		if err != nil || got != want {
			t.Errorf("ParseTarget(%q) = %+v, %v; want %+v", raw, got, err, want)
		}
		if err := got.Valid(); err != nil {
			t.Errorf("%+v.Valid() = %v", got, err)
		}
	}
	for _, raw := range []string{"http://github.com/o/r", "https://user:pw@github.com/o/r", "https://github.com/o/r/tree/main",
		"https://github.com:8443/o/r", "https://github.com/", "https://github.com/../r", "https://github.com/o/r?x=1", "ftp://github.com/o"} {
		if _, err := ParseTarget(raw); err == nil {
			t.Errorf("ParseTarget(%q) accepted an invalid URL", raw)
		}
	}
	// Enterprise targets and Enterprise hosts are refused with a pointer to the
	// migration notes, never rewritten to a github.com target.
	for raw, want := range map[string]Target{
		"https://github.com/enterprises/acme":    {"github.com", "enterprise", "acme"},
		"https://ghe.example.com/team/service-1": {"ghe.example.com", "repo", "team/service-1"},
		"https://octo.ghe.com/team":              {"octo.ghe.com", "org", "team"},
	} {
		got, err := ParseTarget(raw)
		if err == nil || !strings.Contains(err.Error(), "migration") || got != want {
			t.Errorf("ParseTarget(%q) = %+v, %v; want refusal of %+v", raw, got, err, want)
		}
		if err := want.Valid(); err != nil {
			t.Errorf("a legacy record target must stay readable: %+v: %v", want, err)
		}
	}
	org, _ := ParseTarget("https://github.com/octo")
	if org.SettingsURL() != "https://github.com/organizations/octo/settings/actions/runners/new" {
		t.Errorf("org settings URL = %s", org.SettingsURL())
	}
}

func valid() Request {
	target, _ := ParseTarget("https://github.com/octo/app")
	return Request{Target: target, Name: "build-01", Labels: []string{"gpu"}, User: "ghr-build-01", CreateUser: true, StartAtBoot: true}
}

func TestValidate(t *testing.T) {
	r := valid()
	if err := r.Validate(); err != nil {
		t.Fatalf("valid request rejected: %v", err)
	}
	cases := map[string]func(*Request){
		"runner name":      func(r *Request) { r.Name = "-bad name" },
		"standard profile": func(r *Request) { r.Docker, r.DockerRootful = true, true },
		"profile must":     func(r *Request) { r.Profile = "open" },
		"outbound must":    func(r *Request) { r.Outbound = "ssh" },
		"added by the":     func(r *Request) { r.Labels = []string{"Self-Hosted"} },
		"listed twice":     func(r *Request) { r.Labels = []string{"a", "A"} },
		"runner groups":    func(r *Request) { r.Group = "Default" },
		"not root":         func(r *Request) { r.User = "root" },
		"system location":  func(r *Request) { r.Workspace = "/etc/runner" },
		"normalized":       func(r *Request) { r.Folders = []FolderGrant{{Path: "/home/me/../x", Access: ReadOnly}} },
		"read or write":    func(r *Request) { r.Folders = []FolderGrant{{Path: "/home/me/x", Access: "all"}} },
		"manager's own":    func(r *Request) { r.Workspace = Base + "/state" },
		"invalid runner":   func(r *Request) { r.Target.Scope = "org" },
		"absolute":         func(r *Request) { r.Workspace = "work" },
		"at most 20":       func(r *Request) { r.Folders = make([]FolderGrant, 21) },
	}
	if runtime.GOOS == "windows" { // these POSIX paths are not absolute on Windows; host_windows_test covers its rules
		delete(cases, "system location")
		delete(cases, "manager's own")
	}
	for want, mutate := range cases {
		r := valid()
		mutate(&r)
		if err := r.Validate(); err == nil || !strings.Contains(err.Error(), want) {
			t.Errorf("%s: Validate() = %v", want, err)
		}
	}
}

func TestReviewNamesEveryChange(t *testing.T) {
	r := valid()
	r.Docker, r.DockerRootful, r.Profile = true, true, Standard
	r.Folders = []FolderGrant{{Path: "/home/me/data", Access: ReadOnly}}
	items := r.Review("linux", "registration token", []string{"libicu74"})
	var titles []string
	for _, item := range items {
		titles = append(titles, item.Title)
	}
	if got := strings.Join(titles, "|"); got != "GitHub target|Runner|Service|Operating-system user|Workspace|Extra folders|Docker|Outbound network|Dependencies" {
		t.Fatalf("review sections = %s", got)
	}
	if items[6].Risk == "" || !strings.Contains(items[5].Detail, "Read only: /home/me/data") {
		t.Fatalf("review hides a risk or folder: %+v", items)
	}
	r.Profile, r.DockerRootful, r.Outbound = "", false, OutboundWeb
	restricted := r.Review("linux", "registration token", nil)
	if got := fmt.Sprint(restricted); !strings.Contains(got, "Service sandbox") || !strings.Contains(got, "Rootless Docker") ||
		!strings.Contains(got, "SSH and SFTP login denied") || !strings.Contains(got, "SSH and every other port are blocked") {
		t.Fatalf("restricted review misses a control: %s", got)
	}
	if DefaultUser("Build.Runner_01") != "ghr-build-runner-01" {
		t.Fatalf("DefaultUser = %s", DefaultUser("Build.Runner_01"))
	}
}
