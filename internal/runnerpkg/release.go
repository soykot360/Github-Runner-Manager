package runnerpkg

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"time"
)

var versionPattern = regexp.MustCompile(`^[0-9]{1,4}\.[0-9]{1,4}\.[0-9]{1,4}$`)

// releaseAPI is where release metadata comes from; tests replace it.
var releaseAPI = "https://api.github.com/repos/actions/runner/releases"

type release struct {
	Tag    string `json:"tag_name"`
	Body   string `json:"body"`
	Draft  bool   `json:"draft"`
	Pre    bool   `json:"prerelease"`
	Assets []struct {
		Name string `json:"name"`
		Size int64  `json:"size"`
	} `json:"assets"`
}

func fetchRelease(ctx context.Context, rt http.RoundTripper, path string) (release, error) {
	ctx, cancel := context.WithTimeout(ctx, 30*time.Second)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, releaseAPI+path, nil)
	if err != nil {
		return release{}, err
	}
	req.Header.Set("Accept", "application/vnd.github+json")
	client := &http.Client{Transport: rt, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	resp, err := client.Do(req)
	if err != nil {
		return release{}, err
	}
	defer resp.Body.Close()
	if resp.StatusCode == http.StatusNotFound {
		return release{}, errors.New("no such actions/runner release")
	}
	if (resp.StatusCode == http.StatusForbidden || resp.StatusCode == http.StatusTooManyRequests) && resp.Header.Get("X-RateLimit-Remaining") == "0" {
		limit := "GitHub's limit for release lookups from this network address is used up"
		if reset, err := strconv.ParseInt(resp.Header.Get("X-RateLimit-Reset"), 10, 64); err == nil {
			limit += " until " + time.Unix(reset, 0).UTC().Format("15:04") + " UTC"
		}
		return release{}, errors.New(limit + "; nothing was changed, try again then")
	}
	if resp.StatusCode != http.StatusOK {
		return release{}, fmt.Errorf("actions/runner release lookup returned HTTP %d", resp.StatusCode)
	}
	var r release
	if err := json.NewDecoder(io.LimitReader(resp.Body, 4<<20)).Decode(&r); err != nil {
		return release{}, errors.New("unreadable actions/runner release metadata")
	}
	if r.Draft || r.Pre {
		return release{}, errors.New("that actions/runner release is a draft or prerelease")
	}
	return r, nil
}

// Latest returns the newest published actions/runner version.
func Latest(ctx context.Context) (string, error) {
	t := newTransport()
	defer t.CloseIdleConnections()
	r, err := fetchRelease(ctx, t, "/latest")
	if err != nil {
		return "", err
	}
	v := strings.TrimPrefix(r.Tag, "v")
	if !versionPattern.MatchString(v) {
		return "", errors.New("the latest actions/runner release has an unexpected tag")
	}
	return v, nil
}

// Release describes the official package of version for a platform. The
// pinned version uses the digest compiled into this program; any other
// version uses the SHA-256 that actions/runner publishes in that release's
// notes, read over HTTPS from GitHub, and the asset size GitHub lists.
func Release(ctx context.Context, version, goos, goarch string) (Asset, error) {
	if version == "" || version == Version {
		return ForPlatform(goos, goarch)
	}
	t := newTransport()
	defer t.CloseIdleConnections()
	return release2asset(ctx, t, version, goos, goarch)
}

func release2asset(ctx context.Context, rt http.RoundTripper, version, goos, goarch string) (Asset, error) {
	if !versionPattern.MatchString(version) {
		return Asset{}, errors.New("runner version must look like 2.338.2")
	}
	entry, ok := packages[goos+"/"+goarch]
	if !ok {
		return Asset{}, fmt.Errorf("no runner package for %s/%s", goos, goarch)
	}
	r, err := fetchRelease(ctx, rt, "/tags/v"+version)
	if err != nil {
		return Asset{}, err
	}
	marker := regexp.MustCompile(`<!-- BEGIN SHA ` + regexp.QuoteMeta(entry.platform) + ` -->\s*([0-9a-fA-F]{64})\s*<!-- END SHA ` + regexp.QuoteMeta(entry.platform) + ` -->`)
	m := marker.FindStringSubmatch(r.Body)
	if m == nil {
		return Asset{}, fmt.Errorf("release v%s publishes no SHA-256 for %s; it cannot be verified", version, entry.platform)
	}
	digest, _ := hex.DecodeString(m[1])
	extension := ".tar.gz"
	if goos == "windows" {
		extension = ".zip"
	}
	asset := Asset{Version: version, Name: "actions-runner-" + entry.platform + "-" + version + extension}
	copy(asset.SHA256[:], digest)
	for _, a := range r.Assets {
		if a.Name == asset.Name {
			asset.Size = a.Size
		}
	}
	if asset.Size <= 0 || asset.Size > maxBundleSize {
		return Asset{}, fmt.Errorf("release v%s has no usable %s asset", version, asset.Name)
	}
	return asset, nil
}
