package toolchain

import (
	"bufio"
	"bytes"
	"context"
	"fmt"
	"net/url"
	"path"
	"strconv"
	"strings"
)

// Index locations; tests point them at local servers.
var (
	nodeBase     = "https://nodejs.org/dist"
	goIndex      = "https://go.dev/dl/?mode=json&include=all"
	goDownload   = "https://go.dev/dl/"
	pyManifest   = "https://raw.githubusercontent.com/actions/python-versions/main/versions-manifest.json"
	githubAPI    = "https://api.github.com"
	adoptiumBase = "https://api.adoptium.net"
	dotnetIndex  = "https://builds.dotnet.microsoft.com/dotnet/release-metadata/releases-index.json"
)

var (
	nodeHosts   = []string{"nodejs.org"}
	goHosts     = []string{"go.dev", "dl.google.com"}
	pyHosts     = []string{"raw.githubusercontent.com", "api.github.com", "github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com"}
	javaHosts   = []string{"api.adoptium.net", "github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com"}
	dotnetHosts = []string{"builds.dotnet.microsoft.com", "dotnetcli.blob.core.windows.net", "dotnetcli.azureedge.net", "download.visualstudio.microsoft.com"}
)

func host(raw string) string {
	u, _ := url.Parse(raw)
	if u == nil {
		return ""
	}
	return u.Hostname()
}

// withHost adds the host of a test index to a host list.
func withHost(hosts []string, raw string) []string {
	if allowHTTP {
		return append(hosts, host(raw))
	}
	return hosts
}

func exe(p Platform, name string) string {
	if p.OS == "windows" {
		return name + ".exe"
	}
	return name
}

// --- Node.js -------------------------------------------------------------

type node struct{}

type nodeRelease struct {
	Version string   `json:"version"`
	LTS     any      `json:"lts"`
	Files   []string `json:"files"`
}

func (node) Name() string      { return "node" }
func (node) CacheName() string { return "node" }

func (node) files(p Platform) (file, plat, ext string, err error) {
	arch, err := cacheArch(p.Arch)
	if err != nil {
		return "", "", "", err
	}
	switch p.OS {
	case "linux":
		return "linux-" + arch, "linux-" + arch, "tar.gz", nil
	case "darwin":
		return "osx-" + arch + "-tar", "darwin-" + arch, "tar.gz", nil
	case "windows":
		return "win-" + arch + "-zip", "win-" + arch, "zip", nil
	}
	return "", "", "", errNoBuild
}

func (n node) releases(ctx context.Context, p Platform) ([]nodeRelease, error) {
	var all []nodeRelease
	if err := getJSON(ctx, nodeBase+"/index.json", withHost(nodeHosts, nodeBase), &all); err != nil {
		return nil, err
	}
	file, _, _, err := n.files(p)
	if err != nil {
		return nil, err
	}
	var out []nodeRelease
	for _, r := range all {
		if strings.Contains(r.Version, "-") {
			continue // nightlies, alphas and release candidates
		}
		for _, f := range r.Files {
			if f == file {
				r.Version = strings.TrimPrefix(r.Version, "v")
				out = append(out, r)
				break
			}
		}
	}
	return out, nil
}

func (n node) Versions(ctx context.Context, p Platform) ([]string, error) {
	rs, err := n.releases(ctx, p)
	var out []string
	for _, r := range rs {
		out = append(out, r.Version)
	}
	return sortDesc(out), err
}

func (n node) Resolve(ctx context.Context, spec string, p Platform) (Artifact, error) {
	rs, err := n.releases(ctx, p)
	if err != nil {
		return Artifact{}, err
	}
	var candidates []string
	for _, r := range rs {
		if lts, _ := r.LTS.(string); spec != "lts" || lts != "" {
			candidates = append(candidates, r.Version)
		}
	}
	match := spec
	if spec == "lts" {
		match = ""
	}
	version, err := newest(candidates, match)
	if err != nil {
		return Artifact{}, err
	}
	_, plat, ext, _ := n.files(p)
	name := "node-v" + version + "-" + plat + "." + ext
	sums, err := get(ctx, nodeBase+"/v"+version+"/SHASUMS256.txt", withHost(nodeHosts, nodeBase), 1<<20)
	if err != nil {
		return Artifact{}, err
	}
	sum := ""
	s := bufio.NewScanner(bytes.NewReader(sums))
	for s.Scan() {
		if f := strings.Fields(s.Text()); len(f) == 2 && f[1] == name {
			sum = f[0]
		}
	}
	if sum == "" {
		return Artifact{}, fmt.Errorf("Node.js publishes no SHA-256 for %s", name)
	}
	arch, _ := cacheArch(p.Arch)
	return Artifact{Tool: "node", Version: version, Arch: arch, URL: nodeBase + "/v" + version + "/" + name, SHA256: sum,
		Format: ext, Strip: 1, Hosts: withHost(nodeHosts, nodeBase)}, nil
}

func (node) Binary(p Platform) (string, []string) {
	if p.OS == "windows" {
		return "node.exe", []string{"--version"}
	}
	return "bin/node", []string{"--version"}
}

// --- Go ------------------------------------------------------------------

type golang struct{}

type goRelease struct {
	Version string `json:"version"`
	Stable  bool   `json:"stable"`
	Files   []struct {
		Filename, OS, Arch, SHA256, Kind string
		Size                             int64
	} `json:"files"`
}

func (golang) Name() string      { return "go" }
func (golang) CacheName() string { return "go" }

func (golang) find(ctx context.Context, p Platform) (map[string]Artifact, error) {
	var rs []goRelease
	if err := getJSON(ctx, goIndex, withHost(goHosts, goIndex), &rs); err != nil {
		return nil, err
	}
	arch, err := cacheArch(p.Arch)
	if err != nil {
		return nil, err
	}
	out := map[string]Artifact{}
	for _, r := range rs {
		if !r.Stable {
			continue
		}
		v := strings.TrimPrefix(r.Version, "go")
		for _, f := range r.Files {
			if f.Kind == "archive" && f.OS == p.OS && f.Arch == p.Arch {
				format := "tar.gz"
				if strings.HasSuffix(f.Filename, ".zip") {
					format = "zip"
				}
				out[v] = Artifact{Tool: "go", Version: v, Arch: arch, URL: goDownload + f.Filename, SHA256: f.SHA256, Size: f.Size,
					Format: format, Strip: 1, Hosts: withHost(goHosts, goDownload)}
			}
		}
	}
	return out, nil
}

func (g golang) Versions(ctx context.Context, p Platform) ([]string, error) {
	all, err := g.find(ctx, p)
	var out []string
	for v := range all {
		out = append(out, v)
	}
	return sortDesc(out), err
}

func (g golang) Resolve(ctx context.Context, spec string, p Platform) (Artifact, error) {
	all, err := g.find(ctx, p)
	if err != nil {
		return Artifact{}, err
	}
	var vs []string
	for v := range all {
		vs = append(vs, v)
	}
	v, err := newest(vs, spec)
	return all[v], err
}

func (golang) Binary(p Platform) (string, []string) {
	return "bin/" + exe(p, "go"), []string{"version"}
}

// --- Python (actions/python-versions builds) -----------------------------

type python struct{}

type pyRelease struct {
	Version string `json:"version"`
	Stable  bool   `json:"stable"`
	Files   []struct {
		Filename        string `json:"filename"`
		Arch            string `json:"arch"`
		Platform        string `json:"platform"`
		PlatformVersion string `json:"platform_version"`
		DownloadURL     string `json:"download_url"`
	} `json:"files"`
}

func (python) Name() string      { return "python" }
func (python) CacheName() string { return "Python" }

func (python) builds(ctx context.Context, p Platform) (map[string]pyRelease, map[string]int, error) {
	var rs []pyRelease
	if err := getJSON(ctx, pyManifest, withHost(pyHosts, pyManifest), &rs); err != nil {
		return nil, nil, err
	}
	arch, err := cacheArch(p.Arch)
	if err != nil {
		return nil, nil, err
	}
	plat := map[string]string{"linux": "linux", "darwin": "darwin", "windows": "win32"}[p.OS]
	if p.OS == "linux" && p.UbuntuVersion == "" {
		return nil, nil, fmt.Errorf("the actions/python-versions builds are for Ubuntu; install Python with the distribution's packages instead")
	}
	out, idx := map[string]pyRelease{}, map[string]int{}
	for _, r := range rs {
		if !r.Stable {
			continue
		}
		for i, f := range r.Files {
			if f.Platform == plat && f.Arch == arch && (p.OS != "linux" || f.PlatformVersion == p.UbuntuVersion) && !strings.Contains(f.Filename, "freethreaded") {
				out[r.Version], idx[r.Version] = r, i
				break
			}
		}
	}
	return out, idx, nil
}

func (py python) Versions(ctx context.Context, p Platform) ([]string, error) {
	all, _, err := py.builds(ctx, p)
	var out []string
	for v := range all {
		out = append(out, v)
	}
	return sortDesc(out), err
}

func (py python) Resolve(ctx context.Context, spec string, p Platform) (Artifact, error) {
	all, idx, err := py.builds(ctx, p)
	if err != nil {
		return Artifact{}, err
	}
	var vs []string
	for v := range all {
		vs = append(vs, v)
	}
	v, err := newest(vs, spec)
	if err != nil {
		return Artifact{}, err
	}
	f := all[v].Files[idx[v]]
	// The manifest has no digests; GitHub publishes one per release asset.
	u, err := url.Parse(f.DownloadURL)
	if err != nil {
		return Artifact{}, err
	}
	parts := strings.Split(u.Path, "/")
	if len(parts) < 3 || parts[len(parts)-3] != "download" {
		return Artifact{}, fmt.Errorf("unexpected Python download location %s", f.DownloadURL)
	}
	tag := parts[len(parts)-2]
	var rel struct {
		Assets []struct {
			Name   string `json:"name"`
			Digest string `json:"digest"`
			Size   int64  `json:"size"`
		} `json:"assets"`
	}
	if err := getJSON(ctx, githubAPI+"/repos/actions/python-versions/releases/tags/"+url.PathEscape(tag), withHost(pyHosts, githubAPI), &rel); err != nil {
		return Artifact{}, err
	}
	for _, a := range rel.Assets {
		if a.Name == f.Filename && strings.HasPrefix(a.Digest, "sha256:") {
			format := "tar.gz"
			if strings.HasSuffix(f.Filename, ".zip") {
				format = "zip"
			}
			return Artifact{Tool: "python", Version: v, Arch: f.Arch, URL: f.DownloadURL, SHA256: strings.TrimPrefix(a.Digest, "sha256:"),
				Size: a.Size, Format: format, Hosts: withHost(withHost(pyHosts, f.DownloadURL), githubAPI)}, nil
		}
	}
	return Artifact{}, fmt.Errorf("GitHub publishes no digest for %s", f.Filename)
}

func (python) Binary(p Platform) (string, []string) {
	if p.OS == "windows" {
		return "python.exe", []string{"--version"}
	}
	return "bin/python3", []string{"--version"}
}

// --- Java (Eclipse Temurin) ----------------------------------------------

type temurin struct{}

type adoptiumRelease struct {
	Binaries []struct {
		Package struct {
			Name     string `json:"name"`
			Link     string `json:"link"`
			Checksum string `json:"checksum"`
			Size     int64  `json:"size"`
		} `json:"package"`
	} `json:"binaries"`
	VersionData struct {
		Semver string `json:"semver"`
	} `json:"version_data"`
}

func (temurin) Name() string      { return "java" }
func (temurin) CacheName() string { return "Java_Temurin-Hotspot_jdk" }

func (temurin) query(p Platform) (string, error) {
	arch := map[string]string{"amd64": "x64", "arm64": "aarch64"}[p.Arch]
	osName := map[string]string{"linux": "linux", "darwin": "mac", "windows": "windows"}[p.OS]
	if arch == "" || osName == "" {
		return "", errNoBuild
	}
	return "?architecture=" + arch + "&image_type=jdk&jvm_impl=hotspot&os=" + osName + "&vendor=eclipse&page_size=50&sort_order=DESC", nil
}

func (t temurin) feature(ctx context.Context, spec string) (string, error) {
	if f, _, _ := strings.Cut(strings.TrimPrefix(spec, "v"), "."); f != "" && f != "latest" && f != "lts" {
		return f, nil
	}
	var info struct {
		LTS int `json:"most_recent_lts"`
	}
	if err := getJSON(ctx, adoptiumBase+"/v3/info/available_releases", withHost(javaHosts, adoptiumBase), &info); err != nil {
		return "", err
	}
	return strconv.Itoa(info.LTS), nil
}

func (t temurin) releases(ctx context.Context, feature string, p Platform) ([]adoptiumRelease, error) {
	q, err := t.query(p)
	if err != nil {
		return nil, err
	}
	var rs []adoptiumRelease
	err = getJSON(ctx, adoptiumBase+"/v3/assets/feature_releases/"+url.PathEscape(feature)+"/ga"+q, withHost(javaHosts, adoptiumBase), &rs)
	return rs, err
}

func javaVersion(semver string) string { return strings.ReplaceAll(semver, "+", "-") }

func (t temurin) Versions(ctx context.Context, p Platform) ([]string, error) {
	f, err := t.feature(ctx, "")
	if err != nil {
		return nil, err
	}
	rs, err := t.releases(ctx, f, p)
	var out []string
	for _, r := range rs {
		out = append(out, javaVersion(r.VersionData.Semver))
	}
	return sortDesc(out), err
}

func (t temurin) Resolve(ctx context.Context, spec string, p Platform) (Artifact, error) {
	f, err := t.feature(ctx, spec)
	if err != nil {
		return Artifact{}, err
	}
	rs, err := t.releases(ctx, f, p)
	if err != nil {
		return Artifact{}, err
	}
	if spec == "lts" {
		spec = ""
	}
	arch, _ := cacheArch(p.Arch)
	var best *adoptiumRelease
	for i, r := range rs {
		plain, _, _ := strings.Cut(r.VersionData.Semver, "+")
		if len(r.Binaries) > 0 && Matches(plain, spec) && (best == nil || Compare(r.VersionData.Semver, best.VersionData.Semver) > 0) {
			best = &rs[i]
		}
	}
	if best == nil {
		return Artifact{}, fmt.Errorf("no Temurin JDK matches %q", spec)
	}
	pkg := best.Binaries[0].Package
	format := "tar.gz"
	if strings.HasSuffix(pkg.Name, ".zip") {
		format = "zip"
	}
	return Artifact{Tool: "java", Version: javaVersion(best.VersionData.Semver), Arch: arch, URL: pkg.Link, SHA256: pkg.Checksum, Size: pkg.Size,
		Format: format, Strip: 1, Hosts: withHost(javaHosts, pkg.Link)}, nil
}

func (temurin) Binary(p Platform) (string, []string) {
	if p.OS == "darwin" {
		return "Contents/Home/bin/java", []string{"-version"}
	}
	return "bin/" + exe(p, "java"), []string{"-version"}
}

// --- .NET SDK -------------------------------------------------------------

type dotnet struct{}

type dotnetFile struct {
	RID  string `json:"rid"`
	URL  string `json:"url"`
	Hash string `json:"hash"`
	Name string `json:"name"`
}

func (dotnet) Name() string      { return "dotnet" }
func (dotnet) CacheName() string { return "dotnet" }

func (dotnet) sdks(ctx context.Context, spec string, p Platform) (map[string]dotnetFile, error) {
	var index struct {
		Releases []struct {
			Channel string `json:"channel-version"`
			URL     string `json:"releases.json"`
			Phase   string `json:"support-phase"`
		} `json:"releases-index"`
	}
	hosts := withHost(dotnetHosts, dotnetIndex)
	if err := getJSON(ctx, dotnetIndex, hosts, &index); err != nil {
		return nil, err
	}
	arch, err := cacheArch(p.Arch)
	if err != nil {
		return nil, err
	}
	rid := map[string]string{"linux": "linux", "darwin": "osx", "windows": "win"}[p.OS] + "-" + arch
	ext := map[bool]string{true: ".zip", false: ".tar.gz"}[p.OS == "windows"]
	out := map[string]dotnetFile{}
	for _, ch := range index.Releases {
		if (spec != "" && spec != "latest" && !Matches(ch.Channel, firstTwo(spec))) || ch.Phase == "eol" || ch.Phase == "preview" {
			continue
		}
		var rel struct {
			Releases []struct {
				SDKs []struct {
					Version string       `json:"version"`
					Files   []dotnetFile `json:"files"`
				} `json:"sdks"`
			} `json:"releases"`
		}
		if err := getJSON(ctx, ch.URL, withHost(hosts, ch.URL), &rel); err != nil {
			return nil, err
		}
		for _, r := range rel.Releases {
			for _, sdk := range r.SDKs {
				if strings.Contains(sdk.Version, "-") {
					continue // previews
				}
				for _, f := range sdk.Files {
					if f.RID == rid && strings.HasSuffix(f.Name, ext) {
						out[sdk.Version] = f
					}
				}
			}
		}
		if spec == "" || spec == "latest" {
			break // the index lists the newest channel first
		}
	}
	return out, nil
}

func firstTwo(spec string) string {
	parts := strings.SplitN(spec, ".", 3)
	if len(parts) >= 2 {
		return parts[0] + "." + parts[1]
	}
	return parts[0]
}

func (d dotnet) Versions(ctx context.Context, p Platform) ([]string, error) {
	all, err := d.sdks(ctx, "latest", p)
	var out []string
	for v := range all {
		out = append(out, v)
	}
	return sortDesc(out), err
}

func (d dotnet) Resolve(ctx context.Context, spec string, p Platform) (Artifact, error) {
	all, err := d.sdks(ctx, spec, p)
	if err != nil {
		return Artifact{}, err
	}
	var vs []string
	for v := range all {
		vs = append(vs, v)
	}
	v, err := newest(vs, spec)
	if err != nil {
		return Artifact{}, err
	}
	f := all[v]
	arch, _ := cacheArch(p.Arch)
	format := "tar.gz"
	if path.Ext(f.Name) == ".zip" {
		format = "zip"
	}
	return Artifact{Tool: "dotnet", Version: v, Arch: arch, URL: f.URL, SHA512: f.Hash, Format: format, Hosts: withHost(dotnetHosts, f.URL)}, nil
}

func (dotnet) Binary(p Platform) (string, []string) { return exe(p, "dotnet"), []string{"--version"} }
