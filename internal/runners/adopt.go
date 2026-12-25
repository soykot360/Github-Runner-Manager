package runners

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"regexp"
	"strings"
)

// Registration files a configured runner keeps in its folder. They are its
// identity: whoever holds them can take its jobs.
var registrationFiles = []string{".runner", ".credentials", ".credentials_rsaparams"}

var foreignService = regexp.MustCompile(`^actions\.runner\.[A-Za-z0-9._-]{1,200}$`)

// RunnerSettings is what a configured runner folder says about itself.
type RunnerSettings struct {
	ID            int64  `json:"agentId"`
	Name          string `json:"agentName"`
	URL           string `json:"gitHubUrl"`
	Pool          string `json:"poolName"`
	Ephemeral     bool   `json:"ephemeral"`
	DisableUpdate bool   `json:"disableUpdate"`
}

// ReadRunnerFolder reads the settings of a runner set up with config.sh.
func ReadRunnerFolder(dir string) (RunnerSettings, error) {
	var s RunnerSettings
	if !filepath.IsAbs(dir) {
		return s, errors.New("give the runner folder as an absolute path")
	}
	data, err := readPlain(filepath.Join(dir, ".runner"), 64<<10)
	if err != nil {
		return s, fmt.Errorf("%s is not a configured runner folder: %w", dir, err)
	}
	if err := json.Unmarshal(bytes.TrimPrefix(data, []byte("\xef\xbb\xbf")), &s); err != nil || s.Name == "" || s.URL == "" {
		return s, errors.New("the runner settings in " + dir + " are unreadable")
	}
	return s, nil
}

// AdoptRequest builds the request that takes over a runner folder. Labels are
// kept on GitHub; pass them to keep the journal complete.
func AdoptRequest(dir string, labels []string) (Request, error) {
	s, err := ReadRunnerFolder(dir)
	if err != nil {
		return Request{}, err
	}
	t, err := ParseTarget(s.URL)
	if err != nil {
		return Request{}, err
	}
	req := Request{Target: t, Name: s.Name, Labels: labels, Ephemeral: s.Ephemeral, DisableUpdate: s.DisableUpdate,
		User: DefaultUser(s.Name), CreateUser: true, StartAtBoot: true, Adopt: dir}
	if s.Pool != "" && s.Pool != "Default" && t.Scope != "repo" {
		req.Group = s.Pool
	}
	return req, req.Validate()
}

// readPlain reads a regular file that is not a link, and refuses a file
// swapped between the check and the open.
func readPlain(path string, limit int64) ([]byte, error) {
	info, err := os.Lstat(path)
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() {
		return nil, errors.New(filepath.Base(path) + " is not a regular file")
	}
	f, err := openPlain(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	if actual, err := f.Stat(); err != nil || !os.SameFile(info, actual) {
		return nil, errors.New(filepath.Base(path) + " changed while it was read")
	}
	if linked(info) { // another name of a file that this user could not read
		return nil, errors.New(filepath.Base(path) + " has more than one hard link")
	}
	data, err := io.ReadAll(io.LimitReader(f, limit+1))
	if err == nil && int64(len(data)) > limit {
		err = errors.New(filepath.Base(path) + " is too large")
	}
	return data, err
}

// adoptRegistration moves a hand-made runner's registration into the managed
// install: its old service is removed first so two copies never listen, the
// work folder is pointed at the managed workspace, and the old copies of the
// registration files are deleted so the old folder cannot run again.
func adoptRegistration(h Host, rec *Record, acct Account) (string, error) {
	src := rec.Request.Adopt
	info, err := os.Lstat(src)
	if err != nil || !info.IsDir() {
		return "", fmt.Errorf("%s is not a folder", src)
	}
	if !ownedByAdminOr(src, info, ownerUser(rec)) {
		return "", errors.New("the runner folder must belong to you or an administrator")
	}
	s, err := ReadRunnerFolder(src)
	if err != nil {
		return "", err
	}
	if s.Name != rec.Request.Name {
		return "", fmt.Errorf("the folder holds runner %s, not %s", s.Name, rec.Request.Name)
	}
	files := map[string][]byte{}
	for _, name := range registrationFiles {
		path := filepath.Join(src, name)
		if fi, err := os.Lstat(path); err == nil && !ownedByAdminOr(path, fi, ownerUser(rec)) {
			return "", fmt.Errorf("%s belongs to another user", path)
		}
		if files[name], err = readPlain(path, 1<<20); err != nil {
			return "", err
		}
	}
	detail := "No service was installed for it"
	if data, err := readPlain(filepath.Join(src, ".service"), 4096); err == nil {
		if detail, err = removeForeignService(h, src, strings.TrimSpace(string(bytes.TrimPrefix(data, []byte("\xef\xbb\xbf"))))); err != nil {
			return "", fmt.Errorf("stopping the old runner service: %w", err)
		}
	}
	if err := placeRegistration(rec, acct, files); err != nil {
		return "", err
	}
	rec.Registered = true
	if err := rec.save(); err != nil {
		return "", err
	}
	for _, name := range append(registrationFiles, ".service") {
		_ = os.Remove(filepath.Join(src, name))
	}
	return detail + "; took over the registration from " + src + " (delete that folder when you no longer need it)", nil
}

// placeRegistration writes a runner's registration files into its managed
// install, readable only by the runner user, with the managed work folder.
func placeRegistration(rec *Record, acct Account, files map[string][]byte) error {
	var settings map[string]any
	if err := json.Unmarshal(bytes.TrimPrefix(files[".runner"], []byte("\xef\xbb\xbf")), &settings); err != nil || settings == nil {
		return errors.New("the runner settings are unreadable")
	}
	settings["workFolder"] = rec.Request.WorkspaceFor()
	data, err := json.MarshalIndent(settings, "", "  ")
	if err != nil {
		return err
	}
	files[".runner"] = data
	dst := InstallDir(rec.Request.Name)
	for _, name := range registrationFiles {
		path := filepath.Join(dst, name)
		_ = os.Remove(path) // never write through a link the runner user left
		f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
		if err != nil {
			return err
		}
		_, werr := f.Write(files[name])
		if err := errors.Join(werr, f.Close(), giveTo(path, acct)); err != nil {
			return err
		}
	}
	return nil
}

func removeRegistration(name string) {
	for _, f := range registrationFiles {
		_ = os.Remove(filepath.Join(InstallDir(name), f))
	}
}
