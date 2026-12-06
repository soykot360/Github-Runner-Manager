package accounts

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/url"
	"os"
	"regexp"
	"strings"
	"time"

	"github.com/google/uuid"
)

const devicePage = "https://github.com/login/device"

var oauthClientID = regexp.MustCompile(`^[A-Za-z0-9_]{10,80}$`)
var userCodePattern = regexp.MustCompile(`^[A-Z0-9]{4}-[A-Z0-9]{4}$`)
var errInvalidDeviceResponse = errors.New("GitHub returned an invalid device authorization response")

type DevicePrompt struct {
	ID        string    `json:"id"`
	UserCode  string    `json:"user_code"`
	ExpiresAt time.Time `json:"expires_at"`
}

type DeviceSession struct {
	Prompt   DevicePrompt
	config   deviceConfig
	code     string
	interval time.Duration
}

type deviceConfig struct {
	clientID string
	base     string
	client   *http.Client
}

// Build tooling can set this public identifier after registering a project
// OAuth App. Local deployments can provide their own public identifier.
var publicOAuthClientID string

func configuredClientID() string {
	if value := os.Getenv("GHRUNNER_OAUTH_CLIENT_ID"); value != "" {
		return value
	}
	return publicOAuthClientID
}

func DeviceConfigured() bool {
	return oauthClientID.MatchString(configuredClientID())
}

func StartDevice(ctx context.Context, privateRepos bool) (*DeviceSession, error) {
	clientID := configuredClientID()
	if !oauthClientID.MatchString(clientID) {
		return nil, errors.New("browser authorization requires a project OAuth App with device flow enabled")
	}
	config := deviceConfig{clientID: clientID, base: "https://github.com",
		client: &http.Client{Timeout: 15 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error {
			return http.ErrUseLastResponse
		}}}
	return config.start(ctx, privateRepos)
}

func (c deviceConfig) start(ctx context.Context, privateRepos bool) (*DeviceSession, error) {
	scope := "read:org"
	if privateRepos {
		scope += " repo"
	}
	var reply struct {
		DeviceCode string `json:"device_code"`
		UserCode   string `json:"user_code"`
		URI        string `json:"verification_uri"`
		Interval   int    `json:"interval"`
		Expires    int    `json:"expires_in"`
	}
	if err := c.post(ctx, "/login/device/code", url.Values{"client_id": {c.clientID}, "scope": {scope}}, &reply); err != nil {
		return nil, err
	}
	if reply.URI != devicePage || !userCodePattern.MatchString(reply.UserCode) ||
		len(reply.DeviceCode) == 0 || len(reply.DeviceCode) > 512 ||
		reply.Interval < 1 || reply.Interval > 60 || reply.Expires < reply.Interval || reply.Expires > 1800 {
		return nil, errInvalidDeviceResponse
	}
	id, err := uuid.NewRandom()
	if err != nil {
		return nil, err
	}
	return &DeviceSession{
		Prompt: DevicePrompt{ID: id.String(), UserCode: reply.UserCode, ExpiresAt: time.Now().Add(time.Duration(reply.Expires) * time.Second)},
		config: c, code: reply.DeviceCode, interval: time.Duration(reply.Interval) * time.Second,
	}, nil
}

var errDeviceExpired = errors.New("GitHub authorization expired. Start again for a new device code")

func (s *DeviceSession) Wait(ctx context.Context) (string, error) {
	ctx, cancel := context.WithDeadline(ctx, s.Prompt.ExpiresAt)
	defer cancel()
	fields := url.Values{"client_id": {s.config.clientID}, "device_code": {s.code},
		"grant_type": {"urn:ietf:params:oauth:grant-type:device_code"}}
	delay := s.interval
	timer := time.NewTimer(delay)
	defer timer.Stop()
	ended := func() error { // the code expired or the person cancelled, possibly mid-request
		if errors.Is(ctx.Err(), context.DeadlineExceeded) {
			return errDeviceExpired
		}
		return ctx.Err()
	}
	for {
		select {
		case <-ctx.Done():
			return "", ended()
		case <-timer.C:
		}
		var reply struct {
			Token string `json:"access_token"`
			Type  string `json:"token_type"`
			Error string `json:"error"`
			Delay int    `json:"interval"`
		}
		err := s.config.post(ctx, "/login/oauth/access_token", fields, &reply)
		if ctx.Err() != nil {
			return "", ended()
		}
		if err != nil {
			return "", err
		}
		switch reply.Error {
		case "":
			if len(reply.Token) == 0 || len(reply.Token) > 2560 || !strings.EqualFold(reply.Type, "bearer") {
				return "", errInvalidDeviceResponse
			}
			return reply.Token, nil
		case "authorization_pending":
		case "slow_down":
			if reply.Delay > 1800 {
				return "", errInvalidDeviceResponse
			}
			delay = max(delay+5*time.Second, time.Duration(reply.Delay)*time.Second)
		case "access_denied":
			return "", errors.New("authorization was declined on GitHub")
		case "expired_token", "token_expired":
			return "", errDeviceExpired
		default:
			return "", errors.New("GitHub rejected device authorization. Check the OAuth App configuration")
		}
		timer.Reset(delay)
	}
}

func (c deviceConfig) post(ctx context.Context, path string, fields url.Values, dst any) error {
	request, err := http.NewRequestWithContext(ctx, http.MethodPost, c.base+path, strings.NewReader(fields.Encode()))
	if err != nil {
		return errInvalidDeviceResponse
	}
	request.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	request.Header.Set("Accept", "application/json")
	resp, err := c.client.Do(request)
	if err != nil {
		return errors.New("could not reach GitHub authorization. Check your network and retry")
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return errors.New("GitHub could not start or continue browser authorization. Check the device-flow settings and retry")
	}
	raw, err := io.ReadAll(io.LimitReader(resp.Body, (32<<10)+1))
	defer clear(raw)
	if err != nil || len(raw) > 32<<10 || json.Unmarshal(raw, dst) != nil {
		return errInvalidDeviceResponse
	}
	return nil
}
