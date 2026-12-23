// Package appupdate checks and verifies standalone releases without GitHub credentials.
package appupdate

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strings"
	"time"

	"golang.org/x/mod/semver"
)

const (
	Repository    = "soykot360/Github-Runner-Manager"
	repositoryURL = "https://github.com/" + Repository
	sourceRef     = "refs/heads/production"
	metadataLimit = 4 << 20
	packageLimit  = 512 << 20
)

type release struct {
	publicWeb  bool
	Tag        string        `json:"tag_name"`
	Draft      bool          `json:"draft"`
	Immutable  bool          `json:"immutable"`
	Prerelease bool          `json:"prerelease"`
	Published  time.Time     `json:"published_at"`
	Notes      string        `json:"body"`
	Assets     []remoteAsset `json:"assets"`
}

type remoteAsset struct {
	Name   string `json:"name"`
	URL    string `json:"browser_download_url"`
	Size   int64  `json:"size"`
	Digest string `json:"digest"`
}

type Artifact struct {
	Name     string `json:"name"`
	Platform string `json:"platform"`
	Size     int64  `json:"size"`
	SHA256   string `json:"sha256"`
}

type manifest struct {
	Schema       int        `json:"schema"`
	Repository   string     `json:"repository"`
	SourceRef    string     `json:"source_ref"`
	SourceCommit string     `json:"source_commit"`
	Tag          string     `json:"tag"`
	Version      string     `json:"version"`
	Channel      string     `json:"channel"`
	Assets       []Artifact `json:"assets"`
}

type Result struct {
	Current    string    `json:"current"`
	Channel    string    `json:"channel"`
	Status     string    `json:"status"`
	Checked    time.Time `json:"checked"`
	Version    string    `json:"version,omitempty"`
	Source     string    `json:"source_commit,omitempty"`
	Published  time.Time `json:"published,omitempty"`
	Notes      string    `json:"notes,omitempty"`
	ReleaseURL string    `json:"release_url,omitempty"`
	Signing    string    `json:"native_signing,omitempty"`
	Artifact   *Artifact `json:"artifact,omitempty"`
	Path       string    `json:"path,omitempty"`
	Verified   bool      `json:"artifact_verified"`
}

var (
	errRateLimited = errors.New("GitHub release API rate limit reached")
	number         = `(?:0|[1-9][0-9]*)`
	tagPattern     = regexp.MustCompile(`^v` + number + `\.` + number + `\.` + number + `(?:-(?:alpha|beta|rc)\.[1-9][0-9]*)?$`)
	sha256Pattern  = regexp.MustCompile(`^[0-9a-f]{64}$`)
	commitPattern  = regexp.MustCompile(`^[0-9a-f]{40}$`)
)

func eligible(releases []release, current, channel string) []release {
	selected := make([]release, 0)
	for _, item := range releases {
		prerelease := semver.Prerelease(item.Tag) != ""
		if item.Draft || !item.Immutable || !tagPattern.MatchString(item.Tag) ||
			prerelease != item.Prerelease || prerelease && channel == "stable" ||
			semver.Compare(item.Tag, current) <= 0 {
			continue
		}
		selected = append(selected, item)
	}
	slices.SortFunc(selected, func(a, b release) int { return semver.Compare(b.Tag, a.Tag) })
	return selected
}

func platformKey(goos, arch string) string {
	if goos == "darwin" {
		goos = "macos"
	}
	if series := ubuntuSeries(goos); series != "" {
		return series + "_" + arch
	}
	return goos + "_" + arch
}

// ubuntuSeries names the Ubuntu LTS packages built for an older release: 24.04 has its own DEBs
// (ubuntu2404_ARCH). Ubuntu 26.04 keeps the untagged names (ARCH.deb, platform linux_ARCH).
func ubuntuSeries(goos string) string {
	if goos == "linux" && ubuntuRelease() == "24.04" {
		return "ubuntu2404"
	}
	return ""
}

func packageFor(goos, arch, product, version string) string {
	if arch != "amd64" && arch != "arm64" || product != "desktop" && product != "cli" && (product != "portable" || goos != "windows") {
		return ""
	}
	name := "ghrunner-" + product + "_" + version + "_"
	switch goos {
	case "darwin":
		ext := ".dmg"
		if product == "cli" {
			ext = ".tar.gz"
		}
		return name + "macos_" + arch + ext
	case "windows":
		if product == "portable" {
			return "ghrunner-portable_" + version + "_windows_" + arch + ".zip"
		}
		ext := ".zip"
		if product == "desktop" {
			ext = ".exe"
		}
		return name + "windows_" + arch + ext
	case "linux":
		if series := ubuntuSeries(goos); series != "" {
			return name + series + "_" + arch + ".deb"
		}
		return name + arch + ".deb"
	default:
		return ""
	}
}

func packageTag(name, goos, arch, product string) string {
	_, remainder, _ := strings.Cut(name, "_")
	version, _, _ := strings.Cut(remainder, "_")
	tag := "v" + version
	if !tagPattern.MatchString(tag) || name != packageFor(goos, arch, product, version) {
		return ""
	}
	return tag
}

func verifyPayload(reader io.Reader, size int64, digest string) error {
	return copyPayload(io.Discard, reader, size, digest)
}

func copyPayload(writer io.Writer, reader io.Reader, size int64, digest string) error {
	if size <= 0 || size > packageLimit || !sha256Pattern.MatchString(digest) {
		return errors.New("invalid signed package size or checksum")
	}
	hash := sha256.New()
	n, err := io.Copy(io.MultiWriter(writer, hash), io.LimitReader(reader, size+1))
	if err != nil {
		return err
	}
	if n != size || hex.EncodeToString(hash.Sum(nil)) != digest {
		return errors.New("package size or SHA-256 verification failed")
	}
	return nil
}

func httpClient() *http.Client {
	transport := http.DefaultTransport.(*http.Transport).Clone()
	if runtime.GOOS == "linux" && os.Geteuid() == 0 {
		transport.Proxy = nil
	}
	return &http.Client{Transport: transport, Timeout: 3 * time.Minute, CheckRedirect: func(req *http.Request, via []*http.Request) error {
		if len(via) < 5 && req.URL.Scheme == "https" && req.URL.User == nil && req.URL.Port() == "" &&
			(req.URL.Host == "release-assets.githubusercontent.com" || req.URL.Host == "objects.githubusercontent.com") {
			return nil
		}
		return errors.New("unexpected update download redirect")
	}}
}

func get(ctx context.Context, client *http.Client, location string) (io.ReadCloser, error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, location, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("User-Agent", "GitHub-Runner-Manager-Update")
	if req.URL.Host == "api.github.com" {
		req.Header.Set("Accept", "application/vnd.github+json")
		req.Header.Set("X-GitHub-Api-Version", "2026-03-10")
	}
	resp, err := client.Do(req)
	if err != nil {
		return nil, fmt.Errorf("update connection failed: %w", err)
	}
	if resp.StatusCode != http.StatusOK {
		resp.Body.Close()
		if req.URL.Host == "api.github.com" && (resp.StatusCode == 429 || resp.StatusCode == 403 &&
			(resp.Header.Get("X-RateLimit-Remaining") == "0" || resp.Header.Get("Retry-After") != "")) {
			return nil, errRateLimited
		}
		return nil, fmt.Errorf("update service returned HTTP %d", resp.StatusCode)
	}
	return resp.Body, nil
}

func readMetadata(ctx context.Context, client *http.Client, location string, limit int64) ([]byte, error) {
	body, err := get(ctx, client, location)
	if err != nil {
		return nil, err
	}
	defer body.Close()
	data, err := io.ReadAll(io.LimitReader(body, limit+1))
	if err != nil {
		return nil, err
	}
	if int64(len(data)) > limit {
		return nil, errors.New("release metadata exceeds the permitted size")
	}
	return data, nil
}

func apiJSON(ctx context.Context, client *http.Client, endpoint string, dst any) error {
	data, err := readMetadata(ctx, client, "https://api.github.com/repos/"+Repository+endpoint, metadataLimit)
	if err != nil {
		return err
	}
	return json.Unmarshal(data, dst)
}

func releaseURL(tag, name string) string {
	return repositoryURL + "/releases/download/" + tag + "/" + url.PathEscape(name)
}

func publishedAsset(item release, name string) (remoteAsset, error) {
	var found remoteAsset
	expected := releaseURL(item.Tag, name)
	for _, candidate := range item.Assets {
		if candidate.Name != name {
			continue
		}
		if found.Name != "" || candidate.URL != expected || (!item.publicWeb && candidate.Size <= 0) {
			return remoteAsset{}, errors.New("release has an invalid or duplicate asset")
		}
		found = candidate
	}
	if found.Name == "" {
		return remoteAsset{}, fmt.Errorf("release asset %s is missing", name)
	}
	return found, nil
}

func checkedMetadata(ctx context.Context, client *http.Client, item release, name string) ([]byte, error) {
	asset, err := publishedAsset(item, name)
	if err != nil {
		return nil, err
	}
	if item.publicWeb {
		data, err := readMetadata(ctx, client, asset.URL, metadataLimit)
		if err != nil {
			return nil, err
		}
		digest := sha256.Sum256(data)
		if asset.Digest != "sha256:"+hex.EncodeToString(digest[:]) {
			return nil, errors.New("public release metadata does not match its advertised digest")
		}
		return data, nil
	}
	if asset.Size > metadataLimit {
		return nil, errors.New("release metadata exceeds the permitted size")
	}
	data, err := readMetadata(ctx, client, asset.URL, asset.Size)
	if err != nil {
		return nil, err
	}
	if int64(len(data)) != asset.Size {
		return nil, errors.New("release metadata length mismatch")
	}
	return data, nil
}

// Check fetches public releases and authenticates the metadata and build digest.
func Check(ctx context.Context, current, channel, product string) (Result, error) {
	ctx, cancel := context.WithTimeout(ctx, 2*time.Minute)
	defer cancel()
	client := httpClient()
	result, err := check(ctx, client, current, channel, product, false)
	if errors.Is(err, errRateLimited) {
		result, err = check(ctx, client, current, channel, product, true)
		if err != nil {
			err = fmt.Errorf("GitHub limited API requests and the public release could not be verified: %w", err)
		}
	}
	return result, err
}

func check(ctx context.Context, client *http.Client, current, channel, product string, publicWeb bool) (Result, error) {
	result := Result{Current: current, Channel: channel, Status: "up_to_date"}
	if channel != "stable" && channel != "beta" {
		return result, errors.New("update channel must be stable or beta")
	}
	product = installedProduct(product)
	running := "v" + current
	if !semver.IsValid(running) {
		return result, errors.New("a versioned application build is required for update checks")
	}
	if packageFor(runtime.GOOS, runtime.GOARCH, product, "test") == "" || !compatibleHost(ctx) {
		result.Status = "unsupported_platform"
		result.Checked = time.Now().UTC()
		return result, nil
	}
	var items []release
	var truncated bool
	if publicWeb {
		releases, err := publicReleaseIndex(ctx, client)
		if err != nil {
			return result, err
		}
		truncated = len(releases) >= 10
		for _, item := range releases {
			if semver.Compare(item.Tag, running) > 0 && (channel == "beta" || !item.Prerelease) {
				items = append(items, item)
			}
		}
		slices.SortFunc(items, func(a, b release) int { return semver.Compare(b.Tag, a.Tag) })
	} else {
		var releases []release
		for page := 1; ; page++ {
			var next []release
			if err := apiJSON(ctx, client, fmt.Sprintf("/releases?per_page=30&page=%d", page), &next); err != nil {
				return result, err
			}
			releases = append(releases, next...)
			if len(next) < 30 {
				break
			}
			if page == 10 {
				return result, errors.New("release feed exceeded the supported page limit")
			}
		}
		items = eligible(releases, running, channel)
	}
	for _, item := range items {
		if publicWeb {
			var err error
			item, err = loadPublicRelease(ctx, client, item)
			if err != nil {
				return result, err
			}
		}

		name := packageFor(runtime.GOOS, runtime.GOARCH, product, strings.TrimPrefix(item.Tag, "v"))
		available := slices.ContainsFunc(item.Assets, func(a remoteAsset) bool { return a.Name == name })
		if !available {
			continue
		}
		asset, commit, err := authenticate(ctx, client, item, name, platformKey(runtime.GOOS, runtime.GOARCH))
		if err != nil {
			return result, err
		}
		if err := remember(ctx, channel, item.Tag, commit); err != nil {
			return result, err
		}
		result.Status, result.Artifact, result.Source = "available", &asset, commit
		result.Version, result.Published = strings.TrimPrefix(item.Tag, "v"), item.Published
		runes := []rune(item.Notes)
		result.Notes = string(runes[:min(len(runes), 6000)])
		result.ReleaseURL = repositoryURL + "/releases/tag/" + item.Tag
		result.Signing = map[string]string{"darwin": "Ad-hoc signing; Apple notarization unavailable", "windows": "Trusted Authenticode signing unavailable", "linux": "Release attestation and signed manifest"}[runtime.GOOS]
		result.Checked = time.Now().UTC()
		return result, nil
	}
	if truncated {
		return result, errors.New("the public feed only lists recent releases. Try again after the GitHub API limit resets")
	}
	if err := checkReplay(ctx, channel, running); err != nil {
		return result, err
	}
	if len(items) > 0 {
		result.Status = "no_compatible_package"
	}
	result.Checked = time.Now().UTC()
	return result, nil
}

// VerifyPackage authenticates the release named in the package even if a newer
// release exists. It does not offer that release as an update.
func VerifyPackage(ctx context.Context, current, channel, product, path string) (Result, error) {
	ctx, cancel := context.WithTimeout(ctx, 2*time.Minute)
	defer cancel()
	if channel != "stable" && channel != "beta" {
		return Result{}, errors.New("update channel must be stable or beta")
	}
	name := filepath.Base(path)
	tag := packageTag(name, runtime.GOOS, runtime.GOARCH, product)
	if tag == "" {
		// An update the app itself offers may be the package for a shared folder.
		tag = packageTag(name, runtime.GOOS, runtime.GOARCH, installedProduct(product))
	}
	if tag == "" || (channel == "stable" && semver.Prerelease(tag) != "") {
		return Result{}, errors.New("select a package for this system, product and release channel")
	}
	result, err := publishedPackage(ctx, tag, channel, name, platformKey(runtime.GOOS, runtime.GOARCH))
	if err != nil {
		return Result{}, err
	}
	result.Current = current
	return VerifyFile(result, path)
}

// publishedPackage authenticates one package of the release with this tag.
func publishedPackage(ctx context.Context, tag, channel, name, platform string) (Result, error) {
	client := httpClient()
	var item release
	err := apiJSON(ctx, client, "/releases/tags/"+tag, &item)
	if errors.Is(err, errRateLimited) {
		item, err = loadPublicRelease(ctx, client, release{Tag: tag})
	}
	if err != nil {
		return Result{}, err
	}
	if item.Tag != tag || len(eligible([]release{item}, "", channel)) != 1 {
		return Result{}, errors.New("package must belong to a published, immutable release")
	}
	asset, commit, err := authenticate(ctx, client, item, name, platform)
	if errors.Is(err, errRateLimited) && !item.publicWeb {
		item, err = loadPublicRelease(ctx, client, release{Tag: tag, Published: item.Published})
		if err == nil {
			asset, commit, err = authenticate(ctx, client, item, name, platform)
		}
	}
	if err != nil {
		return Result{}, err
	}
	return Result{Channel: channel, Status: "verified", Checked: time.Now().UTC(),
		Version: strings.TrimPrefix(tag, "v"), Source: commit, Published: item.Published, Artifact: &asset,
		ReleaseURL: repositoryURL + "/releases/tag/" + tag}, nil
}

// DownloadForUbuntu saves the verified package of this exact version for
// another computer, which runs the given Ubuntu release, into directory.
func DownloadForUbuntu(ctx context.Context, version, product, ubuntu, arch, directory string) (Result, error) {
	name, platform := ubuntuPackage(version, product, ubuntu, arch)
	if name == "" {
		return Result{}, fmt.Errorf("there is no package for Ubuntu %s on %s", ubuntu, arch)
	}
	if !tagPattern.MatchString("v" + version) {
		return Result{}, errors.New("only a released version of this app can be installed on another computer")
	}
	checked, cancel := context.WithTimeout(ctx, 2*time.Minute)
	defer cancel()
	result, err := publishedPackage(checked, "v"+version, "beta", name, platform)
	if err != nil {
		return Result{}, err
	}
	return Download(ctx, result, directory)
}

func ubuntuPackage(version, product, ubuntu, arch string) (name, platform string) {
	series := map[string]string{"24.04": "ubuntu2404_", "26.04": ""}
	tag, ok := series[ubuntu]
	if !ok || product != "cli" && product != "desktop" || arch != "amd64" && arch != "arm64" {
		return "", ""
	}
	platform = "linux_" + arch
	if tag != "" {
		platform = tag + arch
	}
	return "ghrunner-" + product + "_" + version + "_" + tag + arch + ".deb", platform
}

func Download(ctx context.Context, result Result, directory string) (Result, error) {
	asset := result.Artifact
	if asset == nil || !tagPattern.MatchString("v"+result.Version) || filepath.Base(asset.Name) != asset.Name {
		return result, errors.New("no authenticated compatible update")
	}
	file, err := os.CreateTemp(directory, ".ghrunner-download-*")
	if err != nil {
		return result, err
	}
	defer os.Remove(file.Name())
	defer file.Close()
	body, err := get(ctx, httpClient(), releaseURL("v"+result.Version, asset.Name))
	if err != nil {
		return result, err
	}
	defer body.Close()
	if err := copyPayload(file, body, asset.Size, asset.SHA256); err != nil {
		return result, err
	}
	if err := file.Close(); err != nil {
		return result, err
	}
	path := filepath.Join(directory, asset.Name)
	if err := os.Link(file.Name(), path); err != nil {
		return result, fmt.Errorf("save verified update without overwriting: %w", err)
	}
	result.Path, result.Verified = path, true
	return result, nil
}

func VerifyFile(result Result, path string) (Result, error) {
	if result.Artifact == nil || filepath.Base(path) != result.Artifact.Name {
		return result, errors.New("select the authenticated package for this system")
	}
	selected, err := os.Lstat(path)
	if err != nil {
		return result, err
	}
	if !selected.Mode().IsRegular() {
		return result, errors.New("update package must be a regular file")
	}
	file, err := os.Open(path)
	if err != nil {
		return result, err
	}
	defer file.Close()
	info, err := file.Stat()
	if err != nil {
		return result, err
	}
	if !info.Mode().IsRegular() || !os.SameFile(selected, info) {
		return result, errors.New("update package changed while opening it")
	}
	if err := verifyPayload(file, result.Artifact.Size, result.Artifact.SHA256); err != nil {
		return result, err
	}
	result.Path, result.Verified = path, true
	return result, nil
}
