package runners

import (
	"strings"
	"testing"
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
	got := strings.Join(sandbox(r, a), "\n")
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
	r.Request.Profile = Standard
	if len(sandbox(r, a)) != 0 {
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
