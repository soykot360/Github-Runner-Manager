package toolchain

import (
	"context"
	"crypto/sha256"
	"crypto/sha512"
	"crypto/tls"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"hash"
	"io"
	"net/http"
	"net/url"
	"os"
	"slices"
	"strings"
	"time"
)

const (
	maxIndex   = 64 << 20
	maxArchive = 2 << 30
)

// transport is replaced in tests.
var transport http.RoundTripper = &http.Transport{
	Proxy:                 http.ProxyFromEnvironment,
	TLSClientConfig:       &tls.Config{MinVersion: tls.VersionTLS12},
	ResponseHeaderTimeout: 30 * time.Second,
}

// allowHTTP lets tests use plain-HTTP servers.
var allowHTTP = false

func client(hosts []string, timeout time.Duration) *http.Client {
	return &http.Client{Transport: transport, Timeout: timeout,
		CheckRedirect: func(req *http.Request, via []*http.Request) error {
			if len(via) > 5 || !allowed(req.URL, hosts) {
				return errors.New("download redirected outside the publisher's hosts")
			}
			return nil
		}}
}

func allowed(u *url.URL, hosts []string) bool {
	return (u.Scheme == "https" || allowHTTP) && u.User == nil && slices.Contains(hosts, u.Hostname())
}

func get(ctx context.Context, raw string, hosts []string, limit int64) ([]byte, error) {
	u, err := url.Parse(raw)
	if err != nil || !allowed(u, hosts) {
		return nil, fmt.Errorf("refusing to read %s: not a publisher host", raw)
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, raw, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("User-Agent", "GitHub-Runner-Manager")
	resp, err := client(hosts, 2*time.Minute).Do(req)
	if err != nil {
		return nil, fmt.Errorf("reading %s: %w", u.Host, err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("%s returned HTTP %d", u.Host+u.Path, resp.StatusCode)
	}
	data, err := io.ReadAll(io.LimitReader(resp.Body, limit+1))
	if err == nil && int64(len(data)) > limit {
		err = errors.New(u.Host + " sent more than expected")
	}
	return data, err
}

func getJSON(ctx context.Context, raw string, hosts []string, v any) error {
	data, err := get(ctx, raw, hosts, maxIndex)
	if err != nil {
		return err
	}
	if err := json.Unmarshal(data, v); err != nil {
		return fmt.Errorf("unreadable index from %s", raw)
	}
	return nil
}

// Download saves an artifact into dir and checks its size and digest. A
// file that does not match is deleted.
func Download(ctx context.Context, a Artifact, dir string) (string, error) {
	var h hash.Hash
	var want string
	switch {
	case len(a.SHA512) == 128:
		h, want = sha512.New(), strings.ToLower(a.SHA512)
	case len(a.SHA256) == 64:
		h, want = sha256.New(), strings.ToLower(a.SHA256)
	default:
		return "", errors.New("refusing to download " + a.Tool + " " + a.Version + ": the publisher gave no digest")
	}
	u, err := url.Parse(a.URL)
	if err != nil || !allowed(u, a.Hosts) {
		return "", errors.New("refusing to download from " + a.URL)
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, a.URL, nil)
	if err != nil {
		return "", err
	}
	req.Header.Set("User-Agent", "GitHub-Runner-Manager")
	resp, err := client(a.Hosts, 30*time.Minute).Do(req)
	if err != nil {
		if ctx.Err() != nil {
			return "", ctx.Err()
		}
		return "", errors.New("downloading " + a.Tool + " " + a.Version + " failed")
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return "", fmt.Errorf("downloading %s %s returned HTTP %d", a.Tool, a.Version, resp.StatusCode)
	}
	limit := int64(maxArchive)
	if a.Size > 0 {
		limit = a.Size
	}
	f, err := os.CreateTemp(dir, ".download-")
	if err != nil {
		return "", err
	}
	n, copyErr := io.Copy(io.MultiWriter(f, h), io.LimitReader(resp.Body, limit+1))
	if err := errors.Join(copyErr, f.Close()); err != nil {
		_ = os.Remove(f.Name())
		return "", err
	}
	if (a.Size > 0 && n != a.Size) || n > maxArchive || hex.EncodeToString(h.Sum(nil)) != want {
		_ = os.Remove(f.Name())
		return "", fmt.Errorf("%s %s does not match the size and digest its publisher gives; nothing was installed", a.Tool, a.Version)
	}
	return f.Name(), nil
}
