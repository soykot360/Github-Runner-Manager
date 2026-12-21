// Package runnerpkg downloads published, pinned GitHub Actions runner packages.
package runnerpkg

import (
	"context"
	"crypto/sha256"
	"crypto/tls"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"time"
)

const Version = "2.339.1"

type Asset struct {
	Version string // empty means the pinned Version
	Name    string
	Size    int64
	SHA256  [sha256.Size]byte
}

// These sizes and digests are from the official actions/runner v2.339.1 release.
var packages = map[string]struct {
	platform string
	size     int64
	digest   string
}{
	"linux/amd64":   {"linux-x64", 142750439, "54f810059f43463d2caf9d57fec2fc04fab8f57fd207c6d77be57ff7f07ba11f"},
	"linux/arm64":   {"linux-arm64", 93126792, "e281e58381a03c67a5f4387b0323ac57c879e24872a46e14570b1ef0690f49d0"},
	"darwin/amd64":  {"osx-x64", 90205283, "f959dbe3ace5e5a606cddbdd3ea71f0fedaffcb9b65e1d1e12732a4282287c35"},
	"darwin/arm64":  {"osx-arm64", 87173018, "7858ee3f0b31047857e4d2a5ab1858ac57dc585152033cc3c806434376826962"},
	"windows/amd64": {"win-x64", 74973562, "f9db00513c1fd98332b2a58c3a4ddc9598074e90f729f465c71a3057048ec54d"},
	"windows/arm64": {"win-arm64", 69834229, "98e8d2782cdd2eb0738d58c721df71dd27bc2fd291c2fc322420d982424f4541"},
}

func ForPlatform(goos, goarch string) (Asset, error) {
	entry, ok := packages[goos+"/"+goarch]
	if !ok {
		return Asset{}, fmt.Errorf("no pinned runner package for %s/%s", goos, goarch)
	}
	digest, err := hex.DecodeString(entry.digest)
	if err != nil || len(digest) != sha256.Size {
		return Asset{}, errors.New("invalid pinned runner digest")
	}
	extension := ".tar.gz"
	if goos == "windows" {
		extension = ".zip"
	}
	return Asset{
		Name:   "actions-runner-" + entry.platform + "-" + Version + extension,
		Size:   entry.size,
		SHA256: [sha256.Size]byte(digest),
	}, nil
}

func (a Asset) version() string {
	if a.Version == "" {
		return Version
	}
	return a.Version
}

// Download saves the pinned asset for the selected OS and architecture in a new
// private directory under parent. A path is returned only after verification.
func Download(ctx context.Context, parent, goos, goarch string) (string, error) {
	asset, err := ForPlatform(goos, goarch)
	if err != nil {
		return "", err
	}
	transport := &http.Transport{
		Proxy:                 http.ProxyFromEnvironment,
		TLSClientConfig:       &tls.Config{MinVersion: tls.VersionTLS12},
		DisableCompression:    true,
		ResponseHeaderTimeout: 30 * time.Second,
	}
	defer transport.CloseIdleConnections()
	return download(ctx, parent, asset, transport)
}

func newTransport() *http.Transport {
	return &http.Transport{
		Proxy:                 http.ProxyFromEnvironment,
		TLSClientConfig:       &tls.Config{MinVersion: tls.VersionTLS12},
		DisableCompression:    true,
		ResponseHeaderTimeout: 30 * time.Second,
	}
}

var (
	errOffsite         = errors.New("runner download redirected outside the allowed GitHub release hosts")
	downloadRetryDelay = 2 * time.Second
)

func download(ctx context.Context, parent string, asset Asset, transport http.RoundTripper) (string, error) {
	client := &http.Client{
		Transport: transport,
		Timeout:   5 * time.Minute,
		CheckRedirect: func(req *http.Request, via []*http.Request) error {
			host := req.URL.Host
			if len(via) > 3 || req.URL.Scheme != "https" || req.URL.User != nil ||
				(host != "release-assets.githubusercontent.com" && host != "objects.githubusercontent.com") {
				return errOffsite
			}
			return nil
		},
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet,
		"https://github.com/actions/runner/releases/download/v"+asset.version()+"/"+asset.Name, nil)
	if err != nil {
		return "", err
	}
	// A dropped connection or a GitHub server error is retried; a refused
	// redirect or any other answer is final.
	var resp *http.Response
	for attempt := 1; ; attempt++ {
		resp, err = client.Do(req)
		if err == nil && resp.StatusCode < 500 {
			break
		}
		if ctx.Err() != nil {
			return "", ctx.Err()
		}
		if err == nil {
			resp.Body.Close()
		}
		if attempt == 3 || errors.Is(err, errOffsite) {
			if err == nil {
				return "", fmt.Errorf("runner download returned HTTP %d", resp.StatusCode)
			}
			// The request's URL can be a short-lived signed CDN link: leave it out.
			var ue *url.Error
			if errors.As(err, &ue) {
				err = ue.Err
			}
			return "", fmt.Errorf("runner download request failed: %w", err)
		}
		select {
		case <-ctx.Done():
			return "", ctx.Err()
		case <-time.After(time.Duration(attempt) * downloadRetryDelay):
		}
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return "", fmt.Errorf("runner download returned HTTP %d", resp.StatusCode)
	}
	if resp.ContentLength >= 0 && resp.ContentLength != asset.Size {
		return "", errors.New("runner archive has an unexpected download size")
	}

	dir, err := os.MkdirTemp(parent, "ghrunner-package-")
	if err != nil {
		return "", err
	}
	keep := false
	defer func() {
		if !keep {
			_ = os.RemoveAll(dir)
		}
	}()
	file, err := os.CreateTemp(dir, ".partial-")
	if err != nil {
		return "", err
	}
	digest := sha256.New()
	n, copyErr := io.Copy(io.MultiWriter(file, digest), io.LimitReader(resp.Body, asset.Size+1))
	closeErr := file.Close()
	if err := errors.Join(copyErr, closeErr); err != nil {
		return "", err
	}
	if n != asset.Size || [sha256.Size]byte(digest.Sum(nil)) != asset.SHA256 {
		return "", errors.New("runner archive does not match its pinned size and SHA-256")
	}
	path := filepath.Join(dir, asset.Name)
	if err := os.Rename(file.Name(), path); err != nil {
		return "", err
	}
	keep = true
	return path, nil
}
