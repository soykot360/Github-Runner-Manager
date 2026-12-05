// Package toolchain finds, downloads and verifies official toolchain builds
// and lays them out in the GitHub Actions tool cache, where actions/setup-*
// find them without downloading.
package toolchain

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"sort"
	"strconv"
	"strings"
)

// Artifact is one verified download of a toolchain version.
type Artifact struct {
	Tool    string   `json:"tool"`
	Version string   `json:"version"` // as the tool cache names it
	Arch    string   `json:"arch"`    // x64 or arm64, as the tool cache names it
	URL     string   `json:"url"`
	SHA256  string   `json:"sha256,omitempty"` // hex
	SHA512  string   `json:"sha512,omitempty"` // hex
	Size    int64    `json:"size,omitempty"`   // 0: unknown, the digest still decides
	Format  string   `json:"format"`           // tar.gz or zip
	Strip   int      `json:"strip"`            // leading folders to drop
	Hosts   []string `json:"-"`                // hosts the download may use, redirects included
}

// Platform is the computer a toolchain is for.
type Platform struct {
	OS, Arch      string // GOOS, GOARCH
	UbuntuVersion string // Linux only: VERSION_ID when the distribution is Ubuntu
}

// Catalog lists and resolves the official builds of one toolchain.
type Catalog interface {
	Name() string      // node, python, go, java, dotnet
	CacheName() string // folder name in the tool cache
	Versions(ctx context.Context, p Platform) ([]string, error)
	Resolve(ctx context.Context, spec string, p Platform) (Artifact, error)
	// Binary is the program, relative to the version folder, whose --version
	// proves the install works.
	Binary(p Platform) (string, []string)
}

// Catalogs are the supported toolchains.
var Catalogs = map[string]Catalog{"node": node{}, "go": golang{}, "python": python{}, "java": temurin{}, "dotnet": dotnet{}}

// Lookup returns the catalog for a tool name.
func Lookup(tool string) (Catalog, error) {
	if c, ok := Catalogs[tool]; ok {
		return c, nil
	}
	names := make([]string, 0, len(Catalogs))
	for n := range Catalogs {
		names = append(names, n)
	}
	sort.Strings(names)
	return nil, fmt.Errorf("unknown toolchain %q; choose %s", tool, strings.Join(names, ", "))
}

func cacheArch(goarch string) (string, error) {
	switch goarch {
	case "amd64":
		return "x64", nil
	case "arm64":
		return "arm64", nil
	}
	return "", fmt.Errorf("no toolchain builds for %s", goarch)
}

// Matches reports whether version satisfies spec: exact, or a prefix of
// whole components ("22" and "22.1" match "22.1.3").
func Matches(version, spec string) bool {
	spec = strings.TrimPrefix(strings.TrimSpace(spec), "v")
	return spec == "" || spec == "latest" || version == spec || strings.HasPrefix(version, spec+".")
}

// ValidSpec rejects specs that could not name a version.
func ValidSpec(spec string) error {
	spec = strings.TrimPrefix(spec, "v")
	if spec == "" || spec == "latest" || spec == "lts" {
		return nil
	}
	for _, part := range strings.Split(spec, ".") {
		if _, err := strconv.Atoi(part); err != nil || len(part) > 9 {
			return fmt.Errorf("version %q: use latest, lts (Node) or numbers like 22, 22.1 or 22.1.3", spec)
		}
	}
	return nil
}

// Compare orders versions by their numeric components.
func Compare(a, b string) int {
	pa, pb := numbers(a), numbers(b)
	for i := 0; i < max(len(pa), len(pb)); i++ {
		var x, y int
		if i < len(pa) {
			x = pa[i]
		}
		if i < len(pb) {
			y = pb[i]
		}
		if x != y {
			return x - y
		}
	}
	return 0
}

func numbers(v string) []int {
	var out []int
	for _, f := range strings.FieldsFunc(v, func(r rune) bool { return r < '0' || r > '9' }) {
		n, _ := strconv.Atoi(f)
		out = append(out, n)
	}
	return out
}

// newest returns the highest version among candidates that matches spec.
func newest(candidates []string, spec string) (string, error) {
	var best string
	for _, v := range candidates {
		if Matches(v, spec) && (best == "" || Compare(v, best) > 0) {
			best = v
		}
	}
	if best == "" {
		return "", fmt.Errorf("no published version matches %q", spec)
	}
	return best, nil
}

func sortDesc(vs []string) []string {
	slices.SortFunc(vs, func(a, b string) int { return Compare(b, a) })
	return slices.Compact(vs)
}

var errNoBuild = errors.New("no official build for this computer")
