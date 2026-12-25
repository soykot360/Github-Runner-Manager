package runners

import (
	"os"
	"os/exec"
	"os/user"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"
)

func TestParseACLs(t *testing.T) {
	out := "# file: /d/t\n# owner: root\n# group: root\nuser::rwx\ngroup::r-x\nother::---\n\n" +
		"# file: /d/t/f\n# owner: root\n# group: root\nuser::rw-\nuser:ghr-a:r--\nuser:alice:rwx\t#effective:r-x\ngroup::r--\nmask::r-x\nother::r--\n\n" +
		"# file: /d/t/sp\\040ace\n# owner: root\n# group: root\nuser::rwx\ngroup::r-x\nother::r-x\ndefault:user::rwx\ndefault:user:ghr-a:r-x\ndefault:group::r-x\ndefault:mask::r-x\ndefault:other::r-x\n"
	files := parseACLs(out, "ghr-a")
	if len(files) != 3 {
		t.Fatalf("files = %+v", files)
	}
	f := files[1]
	if f.Path != "/d/t/f" || f.Access != "r--" || f.Mask != "r-x" || !f.named || f.conflict != "user:alice:rwx" {
		t.Fatalf("file with a masked entry = %+v", f)
	}
	d := files[2]
	if d.Path != "/d/t/sp ace" || d.Default != "r-x" || d.DefaultMask != "r-x" || !d.HasDefault || d.namedDefault {
		t.Fatalf("folder with a default entry = %+v", d)
	}
	if files[0].Mask != "" || files[0].named || files[0].HasDefault {
		t.Fatalf("plain folder = %+v", files[0])
	}
}

func TestSandboxUnit(t *testing.T) {
	old := Base
	Base = "/opt/github-runner-manager"
	defer func() { Base = old }()
	r := &Record{Request: valid(), Workspace: "/data/ws", Grants: []AppliedGrant{
		{Path: "/home/me/src", Access: ReadOnly}, {Path: "/srv/cache", Access: ReadWrite}, {Path: "/data/ws", Access: "workspace", Traverse: []string{"/data"}}}}
	r.Request.Docker = true
	a := Account{Name: "ghr-build-01", UID: 990, Home: "/opt/github-runner-manager/home/ghr-build-01"}
	props, err := sandbox(r, a)
	if err != nil {
		t.Fatal(err)
	}
	got := strings.Join(props, "\n")
	for _, want := range []string{"NoNewPrivileges=yes", "ProtectSystem=strict", "ProtectHome=tmpfs", "PrivateTmp=yes",
		`ReadWritePaths="/opt/github-runner-manager/runners/build-01" "/data/ws" "/opt/github-runner-manager/home/ghr-build-01" "/srv/cache"`,
		`BindPaths=-"/run/user/990"`, `BindReadOnlyPaths="/home/me/src"`, `InaccessiblePaths=-"/opt/github-runner-manager/state"`} {
		if !strings.Contains(got, want) {
			t.Errorf("sandbox lacks %s:\n%s", want, got)
		}
	}
	if strings.Contains(got, "RestrictSUIDSGID") {
		t.Error("RestrictSUIDSGID breaks tar on Ubuntu 26.04 (openat2 gets ENOSYS)")
	}
	for _, home := range []string{`/home/x" ReadWritePaths="/etc`, `/home/x%h`, `/home/x\y`, "/home/x\ny"} {
		bad := a
		bad.Home = home
		if _, err := sandbox(r, bad); err == nil {
			t.Errorf("sandbox accepted the home folder %q", home)
		}
	}
	r.Request.Profile = Standard
	if props, err := sandbox(r, a); err != nil || len(props) != 0 {
		t.Fatal("the standard profile must not be sandboxed")
	}
}

func TestOutboundCovers(t *testing.T) {
	if !outboundCovers("meta skuid != 999 accept", 999) || !outboundCovers("meta skuid != { 998, 999 } accept", 999) {
		t.Fatal("listed uid not recognized")
	}
	if outboundCovers("meta skuid != 9990 accept", 999) || outboundCovers("meta skuid != { 998, 1999 } accept", 999) {
		t.Fatal("another uid taken for this one")
	}
}

func TestDependencyAdvice(t *testing.T) {
	missing, libraries := []string{"acl", "libicu", "libssl3t64", "uidmap"}, []string{"libssl.so.3", "libicuuc.so"}
	if got, want := dependencyAdvice(missing, libraries, true),
		"the runner needs libicuuc.so, libssl.so.3, acl, uidmap; install them with: sudo dnf install libicu openssl3-libs acl shadow-utils"; got != want {
		t.Errorf("Fedora advice:\n got %s\nwant %s", got, want)
	}
	if got := dependencyAdvice(missing, libraries, false); strings.Contains(got, "libssl3t64") || !strings.Contains(got, "libssl.so.3") {
		t.Errorf("other systems must be told the library, not a Debian package: %s", got)
	}
}

func TestOtherRootlesskitProfile(t *testing.T) {
	dir := t.TempDir()
	ours := filepath.Join(dir, "github-runner-manager-rootlesskit")
	write := func(name, body string) {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	write("github-runner-manager-rootlesskit", "\"/usr/bin/rootlesskit\" flags=(unconfined) {\n  userns,\n}\n")
	write("firefox", "profile firefox /usr/lib/firefox/firefox flags=(unconfined) {\n  userns,\n}\n")
	if err := os.Mkdir(filepath.Join(dir, "abstractions"), 0o755); err != nil {
		t.Fatal(err)
	}
	if otherRootlesskitProfile(dir, ours) {
		t.Fatal("only our own profile names rootlesskit")
	}
	// What Ubuntu 24.04+ ships in /etc/apparmor.d/rootlesskit.
	write("rootlesskit", "profile rootlesskit /usr/bin/rootlesskit flags=(unconfined) {\n  userns,\n}\n")
	if !otherRootlesskitProfile(dir, ours) {
		t.Fatal("the distribution's rootlesskit profile was not found")
	}
}

// Deleting a runner user once killed database containers whose user had the same ID.
func TestProcessesOfLeavesContainersAlone(t *testing.T) {
	inside := exec.Command("unshare", "--user", "--pid", "--fork", "--kill-child", "sleep", "61.7")
	host := exec.Command("sleep", "61.8")
	for _, c := range []*exec.Cmd{inside, host} {
		if err := c.Start(); err != nil {
			t.Skip(err)
		}
		t.Cleanup(func() { _ = c.Process.Kill(); _ = c.Wait() })
	}
	find := func(args ...string) string {
		out, _ := exec.Command("pgrep", append(args, "-f", "^sleep 61[.][78]$", "-a")...).Output()
		return string(out)
	}
	uid := strconv.Itoa(os.Getuid())
	for range 50 {
		if strings.Contains(find("-u", uid), "61.7") {
			break
		}
		time.Sleep(20 * time.Millisecond)
	}
	if !strings.Contains(find("-u", uid), "61.7") {
		t.Skip("this system doesn't let the test make a process namespace")
	}
	if got := find(processesOf(Account{UID: os.Getuid()})...); strings.Contains(got, "61.7") || !strings.Contains(got, "61.8") {
		t.Errorf("matched %q, want only the process outside the namespace", got)
	}
}

func TestUnusedUID(t *testing.T) {
	uid, err := unusedUID(t.Context())
	if err != nil || uid < 500 || uid > 899 {
		t.Fatal(uid, err)
	}
	if _, err := user.LookupId(strconv.Itoa(uid)); err == nil {
		t.Errorf("user ID %d is taken", uid)
	}
}
