package toolchain

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestVersions(t *testing.T) {
	for _, c := range []struct {
		v, spec string
		want    bool
	}{{"22.1.3", "22", true}, {"22.1.3", "22.1", true}, {"22.10.0", "22.1", false}, {"22.1.3", "v22.1.3", true}, {"3.12.2", "", true}} {
		if Matches(c.v, c.spec) != c.want {
			t.Errorf("Matches(%s, %s) != %v", c.v, c.spec, c.want)
		}
	}
	if v, _ := newest([]string{"1.9.9", "1.10.0", "1.2.0"}, "1"); v != "1.10.0" {
		t.Errorf("numeric order: %s", v)
	}
	if ValidSpec("22.x") == nil || ValidSpec("22.1") != nil || ValidSpec("lts") != nil {
		t.Error("spec validation")
	}
}

type member struct {
	name, body, link string
	dir              bool
}

func tarball(t *testing.T, members []member) string {
	var buf bytes.Buffer
	gz := gzip.NewWriter(&buf)
	tw := tar.NewWriter(gz)
	for _, m := range members {
		h := &tar.Header{Name: m.name, Mode: 0o755, Size: int64(len(m.body)), Typeflag: tar.TypeReg}
		switch {
		case m.dir:
			h.Typeflag, h.Size = tar.TypeDir, 0
		case m.link != "":
			h.Typeflag, h.Linkname, h.Size = tar.TypeSymlink, m.link, 0
		}
		_ = tw.WriteHeader(h)
		_, _ = tw.Write([]byte(m.body))
	}
	_ = tw.Close()
	_ = gz.Close()
	path := filepath.Join(t.TempDir(), "a.tar.gz")
	_ = os.WriteFile(path, buf.Bytes(), 0o600)
	return path
}

func TestExtractStaysInside(t *testing.T) {
	good := tarball(t, []member{{name: "node-v1/", dir: true}, {name: "node-v1/bin/node", body: "#!"}, {name: "node-v1/bin/npm", link: "../lib/npm.js"}, {name: "node-v1/lib/npm.js", body: "x"}})
	dest := filepath.Join(t.TempDir(), "out")
	if err := Extract(context.Background(), good, "tar.gz", 1, dest); err != nil {
		t.Fatal(err)
	}
	if info, err := os.Stat(filepath.Join(dest, "bin", "node")); err != nil || (runtime.GOOS != "windows" && info.Mode().Perm()&0o022 != 0) { // Windows reports synthetic modes; ACLs protect the store there
		t.Fatalf("stripped, never group- or world-writable: %v %v", info, err)
	}
	if target, _ := os.Readlink(filepath.Join(dest, "bin", "npm")); target != filepath.FromSlash("../lib/npm.js") {
		t.Fatalf("in-tree link: %q", target)
	}
	for _, bad := range [][]member{
		{{name: "x/bin/evil", link: "../../../etc/passwd"}},
		{{name: "x/bin/evil", link: "/etc/passwd"}},
		{{name: "../escape", body: "x"}},
	} {
		dest := filepath.Join(t.TempDir(), "out")
		if err := Extract(context.Background(), tarball(t, bad), "tar.gz", 1, dest); err == nil {
			t.Errorf("unsafe archive %+v was accepted", bad)
		}
		if _, err := os.Stat(dest); err == nil {
			t.Error("a refused archive must leave nothing behind")
		}
	}
}

func serve(t *testing.T, routes map[string]string) *httptest.Server {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		body, ok := routes[r.URL.Path]
		if !ok {
			http.NotFound(w, r)
			return
		}
		_, _ = w.Write([]byte(body))
	}))
	t.Cleanup(srv.Close)
	allowHTTP = true
	t.Cleanup(func() { allowHTTP = false })
	return srv
}

func TestNodeCatalogAndVerifiedDownload(t *testing.T) {
	archive := "node archive bytes"
	sum := sha256.Sum256([]byte(archive))
	var srv *httptest.Server
	srv = serve(t, map[string]string{
		"/dist/index.json":                                 `[{"version":"v22.2.0","lts":false,"files":["linux-x64","osx-arm64-tar"]},{"version":"v20.12.1","lts":"Iron","files":["linux-x64","osx-arm64-tar"]},{"version":"v20.11.0","lts":"Iron","files":["linux-x64"]}]`,
		"/dist/v20.12.1/SHASUMS256.txt":                    hex.EncodeToString(sum[:]) + "  node-v20.12.1-darwin-arm64.tar.gz\n",
		"/dist/v20.12.1/node-v20.12.1-darwin-arm64.tar.gz": archive,
	})
	nodeBase = srv.URL + "/dist"
	t.Cleanup(func() { nodeBase = "https://nodejs.org/dist" })
	p := Platform{OS: "darwin", Arch: "arm64"}
	vs, err := node{}.Versions(context.Background(), p)
	if err != nil || strings.Join(vs, ",") != "22.2.0,20.12.1" {
		t.Fatalf("versions for macOS arm64: %v %v", vs, err)
	}
	a, err := node{}.Resolve(context.Background(), "lts", p)
	if err != nil || a.Version != "20.12.1" || a.Arch != "arm64" || a.Strip != 1 {
		t.Fatalf("lts: %+v %v", a, err)
	}
	path, err := Download(context.Background(), a, t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	if data, _ := os.ReadFile(path); string(data) != archive {
		t.Fatal("download content")
	}
	a.SHA256 = strings.Repeat("0", 64)
	if _, err := Download(context.Background(), a, t.TempDir()); err == nil || !strings.Contains(err.Error(), "does not match") {
		t.Fatalf("a wrong digest must be refused: %v", err)
	}
	a.SHA256 = ""
	if _, err := Download(context.Background(), a, t.TempDir()); err == nil {
		t.Fatal("no digest, no download")
	}
}

func TestGoCatalog(t *testing.T) {
	var srv *httptest.Server
	srv = serve(t, map[string]string{
		"/dl/": `[{"version":"go1.23.1","stable":true,"files":[{"filename":"go1.23.1.linux-amd64.tar.gz","os":"linux","arch":"amd64","sha256":"` + strings.Repeat("a", 64) + `","size":5,"kind":"archive"}]},{"version":"go1.24rc1","stable":false,"files":[]}]`,
	})
	goIndex, goDownload = srv.URL+"/dl/", srv.URL+"/dl/"
	t.Cleanup(func() { goIndex, goDownload = "https://go.dev/dl/?mode=json&include=all", "https://go.dev/dl/" })
	a, err := golang{}.Resolve(context.Background(), "1.23", Platform{OS: "linux", Arch: "amd64"})
	if err != nil || a.Version != "1.23.1" || a.Size != 5 || a.Arch != "x64" {
		t.Fatalf("go: %+v %v", a, err)
	}
	if _, err := (golang{}).Resolve(context.Background(), "1.24", Platform{OS: "linux", Arch: "amd64"}); err == nil {
		t.Fatal("unstable releases are not offered")
	}
}

// GHRUNNER_TEST_NETWORK=1 resolves every catalog against the real publishers.
func TestPublishedCatalogs(t *testing.T) {
	if os.Getenv("GHRUNNER_TEST_NETWORK") == "" {
		t.Skip("set GHRUNNER_TEST_NETWORK=1 to query the publishers")
	}
	for _, p := range []Platform{{OS: "linux", Arch: "amd64", UbuntuVersion: "24.04"}, {OS: "darwin", Arch: "arm64"}, {OS: "windows", Arch: "amd64"}} {
		for name, c := range Catalogs {
			a, err := c.Resolve(context.Background(), "latest", p)
			if err != nil {
				t.Errorf("%s on %s/%s: %v", name, p.OS, p.Arch, err)
				continue
			}
			if a.SHA256 == "" && a.SHA512 == "" {
				t.Errorf("%s: no digest", name)
			}
			t.Logf("%s %s/%s: %s %s %s", name, p.OS, p.Arch, a.Version, a.Format, a.URL)
		}
	}
}

func TestPublishedNodeInstalls(t *testing.T) {
	if os.Getenv("GHRUNNER_TEST_NETWORK") == "" {
		t.Skip("set GHRUNNER_TEST_NETWORK=1 to download from nodejs.org")
	}
	p := Platform{OS: runtime.GOOS, Arch: runtime.GOARCH}
	a, err := node{}.Resolve(context.Background(), "lts", p)
	if err != nil || strings.Contains(a.Version, "-") {
		t.Fatalf("lts: %+v %v", a, err)
	}
	dir := t.TempDir()
	archive, err := Download(context.Background(), a, dir)
	if err != nil {
		t.Fatal(err)
	}
	dest := filepath.Join(dir, "tree")
	if err := Extract(context.Background(), archive, a.Format, a.Strip, dest); err != nil {
		t.Fatal(err)
	}
	bin, args := node{}.Binary(p)
	out, err := exec.Command(filepath.Join(dest, bin), args...).CombinedOutput()
	if err != nil || strings.TrimSpace(string(out)) != "v"+a.Version {
		t.Fatalf("node --version: %s %v", out, err)
	}
}
