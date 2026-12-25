//go:build windows

package runners

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/base64"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"os/user"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"time"
	"unicode/utf16"
	"unsafe"

	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/registry"
	"golang.org/x/sys/windows/svc"
	"golang.org/x/sys/windows/svc/eventlog"
	"golang.org/x/sys/windows/svc/mgr"

	"github.com/soykot360/Github-Runner-Manager/internal/noconsole"
	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
)

// NativeHost returns the host implementation for this operating system.
func NativeHost() Host { return windowsHost{} }

type windowsHost struct{}

// denyLogons keeps runner accounts from signing in at the console, over
// Remote Desktop, over the network (SMB, WinRM, OpenSSH) or as a batch job.
// Services still start: they use SeServiceLogonRight.
var denyLogons = []string{"SeDenyInteractiveLogonRight", "SeDenyRemoteInteractiveLogonRight", "SeDenyNetworkLogonRight", "SeDenyBatchLogonRight"}

const serviceLogon = "SeServiceLogonRight"

func (windowsHost) OS() string { return "windows" }

func machineName() (string, error) {
	var buf [windows.MAX_COMPUTERNAME_LENGTH + 1]uint16
	n := uint32(len(buf))
	if err := windows.GetComputerName(&buf[0], &n); err != nil {
		return "", err
	}
	return windows.UTF16ToString(buf[:n]), nil
}

// machineSID is the prefix of every local account's SID.
func machineSID() (string, error) {
	name, err := machineName()
	if err != nil {
		return "", err
	}
	sid, _, _, err := windows.LookupSID("", name)
	if err != nil {
		return "", err
	}
	return sid.String(), nil
}

func (windowsHost) LookupUser(name string) (Account, bool, error) {
	machine, err := machineName()
	if err != nil {
		return Account{}, false, err
	}
	qualified := name // os/user names accounts MACHINE\name or DOMAIN\name already
	if !strings.Contains(name, `\`) {
		qualified = machine + `\` + name
	}
	sid, _, kind, err := windows.LookupSID("", qualified)
	if errors.Is(err, windows.ERROR_NONE_MAPPED) {
		return Account{Name: name}, false, nil
	}
	if err != nil {
		return Account{}, false, err
	}
	if kind != windows.SidTypeUser {
		return Account{}, false, fmt.Errorf("%s is a group or built-in name, not a user account", name)
	}
	a := Account{Name: name, SID: sid.String(), UID: rid(sid.String())}
	u, err := user.LookupId(a.SID)
	if err != nil {
		return Account{}, false, err
	}
	a.Home = u.HomeDir
	groups, _ := u.GroupIds()
	a.Admin = slices.Contains(groups, sidAdmins)
	return a, true, nil
}

func randomPassword() (string, error) {
	b := make([]byte, 30)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	// The suffix meets any complexity policy; the random part carries the strength.
	return base64.RawURLEncoding.EncodeToString(b) + "aA1!", nil
}

// CreateUser adds a local account nobody knows the password of. It can only
// start runner services: every kind of sign-in is denied from the start.
func (h windowsHost) CreateUser(name, _ string) (Account, error) {
	pw, err := randomPassword()
	if err != nil {
		return Account{}, err
	}
	if err := netUserAdd(name, pw, "GitHub Actions runner account managed by GitHub Runner Manager"); err != nil {
		return Account{}, fmt.Errorf("create user %s: %w", name, err)
	}
	a, ok, err := h.LookupUser(name)
	if err != nil || !ok {
		return Account{}, errors.Join(errors.New("the new user could not be found"), err)
	}
	sid, err := windows.StringToSid(a.SID)
	if err != nil {
		return Account{}, err
	}
	return a, setRights(sid, true, denyLogons...)
}

func (windowsHost) DeleteUser(a Account) error {
	sid, err := windows.StringToSid(a.SID)
	if err != nil {
		return err
	}
	// The account goes only after its profile: a retry then still finds it.
	if err := deleteProfile(a.SID); err != nil {
		return err
	}
	return errors.Join(netUserDel(a.Name), removeAllRights(sid))
}

// ensureRight gives a an LSA right, recording it first when a lacked it, so
// ReleaseRights takes back only what the manager added.
func ensureRight(a Account, right string) error {
	sid, err := windows.StringToSid(a.SID)
	if err != nil {
		return err
	}
	have, err := accountRights(sid)
	if err != nil {
		return err
	}
	if have[right] {
		return nil
	}
	if err := noteAddedRight(a.Name, right); err != nil {
		return err
	}
	return setRights(sid, true, right)
}

func (windowsHost) ReleaseRights(a Account) error {
	rights, err := loadAddedRights(a.Name)
	if err != nil || len(rights) == 0 {
		return err
	}
	sid, err := windows.StringToSid(a.SID)
	if err != nil {
		return err
	}
	if err := setRights(sid, false, rights...); err != nil {
		return err
	}
	return saveAddedRights(a.Name, nil)
}

func (windowsHost) UserProblems(_ context.Context, a Account) []string {
	var problems []string
	if local, err := machineSID(); err != nil || !strings.HasPrefix(a.SID, local+"-") {
		problems = append(problems, errNotLocal.Error())
	}
	sid, err := windows.StringToSid(a.SID)
	if err != nil {
		return append(problems, "its SID is unusable")
	}
	rights, err := accountRights(sid)
	if err != nil {
		return append(problems, "its sign-in rights could not be read")
	}
	for _, r := range denyLogons[:3] {
		if !rights[r] {
			problems = append(problems, "it can sign in at the console, over Remote Desktop or over the network")
			break
		}
	}
	if u, err := user.LookupId(a.SID); err == nil {
		groups, _ := u.GroupIds()
		if slices.Contains(groups, sidRemoteDesktop) || slices.Contains(groups, sidRemoteManagement) {
			problems = append(problems, "it is in Remote Desktop Users or Remote Management Users")
		}
	}
	return problems
}

// SnapshotACL records the account's own entries on path. Grants change only
// path's explicit entries; what lies below follows through inheritance.
func (windowsHost) SnapshotACL(path string, a Account, recursive bool) (ACLSnapshot, error) {
	aces, protected, err := explicitACEs(path)
	if err != nil {
		return ACLSnapshot{}, err
	}
	mine, _ := aclFor(aces, a.SID)
	return ACLSnapshot{Recursive: recursive, Files: []ACLRecord{{Path: path, Access: strings.Join(mine, ""), HasDefault: protected}}}, nil
}

func (windowsHost) Grant(path string, a Account, access string, _ ACLSnapshot) error {
	mask := map[string]string{"read": maskRead, "write": maskModify}[access]
	if access == "traverse" {
		return nil // every account may pass through folders it cannot open (bypass traverse checking)
	}
	if mask == "" {
		return fmt.Errorf("unknown access %q", access)
	}
	aces, protected, err := explicitACEs(path)
	if err != nil {
		return err
	}
	ace := "(A;OICI;" + mask + ";;;" + a.SID + ")"
	if slices.Contains(aces, ace) {
		return nil
	}
	return setExplicitACEs(path, append(aces, ace), protected)
}

func (windowsHost) RestoreACL(path string, a Account, prior ACLSnapshot) error {
	aces, protected, err := explicitACEs(path)
	if errors.Is(err, windows.ERROR_FILE_NOT_FOUND) || errors.Is(err, windows.ERROR_PATH_NOT_FOUND) {
		return nil
	}
	if err != nil {
		return err
	}
	_, others := aclFor(aces, a.SID)
	for _, f := range prior.Files {
		if samePath(f.Path, path) {
			_, before := daclParts("D:" + f.Access)
			others = append(others, before...)
		}
	}
	return setExplicitACEs(path, others, protected)
}

func (windowsHost) CanAccess(_ context.Context, a Account, path, mode string) bool {
	need := map[string]uint32{"read": uint32(windows.FILE_READ_DATA), "write": uint32(windows.FILE_WRITE_DATA)}[mode]
	if mode == "traverse" {
		return true
	}
	sid, err := windows.StringToSid(a.SID)
	if err != nil || need == 0 {
		return false
	}
	sd, err := fileSD(path)
	if err != nil {
		return false
	}
	granted, err := effectiveAccess(sid, sd)
	return err == nil && granted&need == need
}

const noDocker = "Docker access and container jobs are available for Linux runners only; the runner does not run container jobs on Windows"

func (windowsHost) Docker() (DockerInfo, error) {
	return DockerInfo{Mode: "none", Reason: noDocker, RootlessReason: noDocker}, nil
}
func (windowsHost) DockerGroup(Account, bool) (bool, error) { return false, errors.New(noDocker) }
func (windowsHost) EnableRootless(context.Context, Account) (RootlessState, error) {
	return RootlessState{}, errors.New(noDocker)
}
func (windowsHost) DisableRootless(context.Context, Account, RootlessState) error { return nil }

// RestrictLogins makes sure each listed account has every sign-in denied.
// Accounts that leave the list keep the denial: the manager created them that
// way, and an existing account was only accepted once it already had it.
func (h windowsHost) RestrictLogins(_ context.Context, users []string) error {
	var errs []error
	for _, name := range users {
		a, ok, err := h.LookupUser(name)
		if err != nil || !ok {
			continue
		}
		sid, err := windows.StringToSid(a.SID)
		if err == nil {
			err = setRights(sid, true, denyLogons...)
		}
		errs = append(errs, err)
	}
	return errors.Join(errs...)
}

const firewallGroup = "GitHub Runner Manager outbound"

// outboundScript replaces the manager's firewall rules: the new set is in
// place before the old one goes, so the limit never lapses.
const outboundScript = `$ErrorActionPreference = 'Stop'
$g = '` + firewallGroup + `'
$old = @(Get-NetFirewallRule -Group $g -ErrorAction SilentlyContinue)
if ($env:GHRM_USERS) {
  $tag = [guid]::NewGuid().ToString('N')
  $c = @{ Group = $g; Direction = 'Outbound'; Action = 'Block'; LocalUser = $env:GHRM_USERS; Profile = 'Any' }
  New-NetFirewallRule @c -Name "ghrm-tcp-$tag" -DisplayName "$g (TCP)" -Protocol TCP -RemotePort '1-52','54-79','81-442','444-65535' | Out-Null
  New-NetFirewallRule @c -Name "ghrm-udp-$tag" -DisplayName "$g (UDP)" -Protocol UDP -RemotePort '1-52','54-65535' | Out-Null
  New-NetFirewallRule @c -Name "ghrm-icmp4-$tag" -DisplayName "$g (ICMPv4)" -Protocol ICMPv4 | Out-Null
  New-NetFirewallRule @c -Name "ghrm-icmp6-$tag" -DisplayName "$g (ICMPv6)" -Protocol ICMPv6 | Out-Null
}
$old | Remove-NetFirewallRule`

const outboundStateScript = `$g = '` + firewallGroup + `'
$r = @(Get-NetFirewallRule -Group $g -ErrorAction SilentlyContinue | Where-Object Enabled -eq 'True')
$p = @(Get-NetFirewallProfile | Where-Object Enabled -eq 'True')
$u = ($r | Select-Object -First 1 | Get-NetFirewallSecurityFilter).LocalUser
"rules=$($r.Count) profiles=$($p.Count) users=$u"`

func powershell(ctx context.Context, script string, env ...string) (string, error) {
	root := os.Getenv("SystemRoot")
	if root == "" {
		root = `C:\Windows`
	}
	exe := filepath.Join(root, `System32\WindowsPowerShell\v1.0\powershell.exe`)
	cmd := exec.CommandContext(ctx, exe, "-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script)
	noconsole.Hide(cmd)
	cmd.Env = append([]string{"SystemRoot=" + root, "PSModulePath=" + filepath.Join(root, `System32\WindowsPowerShell\v1.0\Modules`)}, env...)
	var out bytes.Buffer
	cmd.Stdout, cmd.Stderr = &out, &out
	if err := cmd.Run(); err != nil {
		return out.String(), errors.Join(err, errors.New(tail(out.String(), 4)))
	}
	return out.String(), nil
}

// RestrictOutbound blocks every outbound port except DNS, HTTP and HTTPS for
// processes running as these accounts (their RIDs on this computer).
func (windowsHost) RestrictOutbound(ctx context.Context, rids []int) error {
	sddl := ""
	if len(rids) > 0 {
		machine, err := machineSID()
		if err != nil {
			return err
		}
		sddl = "D:"
		for _, r := range rids {
			sddl += fmt.Sprintf("(A;;CC;;;%s-%d)", machine, r)
		}
	}
	_, err := powershell(ctx, outboundScript, "GHRM_USERS="+sddl)
	return err
}

func (windowsHost) Controls(ctx context.Context, r *Record, a Account) []Isolation {
	denied := signInDenied(a)
	out := []Isolation{
		{Name: "Interactive login", Available: true, Enforced: denied, Detail: "Console, Remote Desktop and network sign-in denied; nobody knows the password"},
		{Name: "Administrator rights", Available: true, Enforced: !a.Admin, Detail: a.Name + " is not in Administrators"},
	}
	if r.Request.Outbound == OutboundWeb {
		state, err := powershell(ctx, outboundStateScript)
		ok := err == nil && !strings.Contains(state, "rules=0") && !strings.Contains(state, "profiles=0") && strings.Contains(state, a.SID+")")
		out = append(out, Isolation{Name: "Outbound network", Available: true, Enforced: ok,
			Detail: "Windows Firewall lets only DNS, HTTP and HTTPS leave this computer as " + a.Name + "; it applies while a firewall profile is on"})
	}
	return out
}

func (windowsHost) MissingDependencies(*Request) ([]string, error)      { return []string{}, nil }
func (windowsHost) InstallDependencies(context.Context, []string) error { return nil }

func (windowsHost) Stage(ctx context.Context, dir string, asset runnerpkg.Asset) error {
	bundle, err := runnerpkg.StageAsset(ctx, filepath.Dir(dir), asset, runtime.GOOS)
	if err != nil {
		return err
	}
	defer os.RemoveAll(filepath.Dir(bundle))
	if err := os.RemoveAll(dir); err != nil {
		return err
	}
	if err := os.Rename(bundle, dir); err != nil {
		return err
	}
	return protectFolder(dir, "", "")
}

// managedServices opens every runner service this manager installed.
func managedServices(m *mgr.Mgr, fn func(*mgr.Service) error) error {
	names, err := m.ListServices()
	if err != nil {
		return err
	}
	var errs []error
	for _, n := range names {
		if !strings.HasPrefix(n, ServiceName("")) {
			continue
		}
		s, err := m.OpenService(n)
		if err != nil {
			continue
		}
		errs = append(errs, fn(s))
		s.Close()
	}
	return errors.Join(errs...)
}

// signInDenied reports whether nobody can sign in as the account, which makes
// its password the manager's to replace.
func signInDenied(a Account) bool {
	sid, err := windows.StringToSid(a.SID)
	if err != nil {
		return false
	}
	rights, err := accountRights(sid)
	if err != nil {
		return false
	}
	for _, d := range denyLogons[:3] {
		if !rights[d] {
			return false
		}
	}
	return !a.Admin
}

// newPassword gives the account a fresh random password and hands it to every
// runner service that runs as the account. Nothing keeps a copy. An account
// people can sign in with is refused: replacing its password would lock them out.
func newPassword(a Account) (string, error) {
	if !signInDenied(a) {
		return "", fmt.Errorf("%s is an account people can sign in with; its password stays unchanged. Create a dedicated runner account instead", a.Name)
	}
	pw, err := randomPassword()
	if err != nil {
		return "", err
	}
	if err := netUserSetPassword(a.Name, pw); err != nil {
		return "", fmt.Errorf("set a new password for %s: %w", a.Name, err)
	}
	m, err := mgr.Connect()
	if err != nil {
		return "", err
	}
	defer m.Disconnect()
	return pw, managedServices(m, func(s *mgr.Service) error {
		c, err := s.Config()
		if err != nil || !strings.EqualFold(c.ServiceStartName, `.\`+a.Name) {
			return err
		}
		c.Password = pw
		return s.UpdateConfig(c)
	})
}

// RunAs runs a runner script as the runner account, never as administrator:
// the install folder is the account's, so its files must not run elevated.
func (windowsHost) RunAs(ctx context.Context, a Account, dir string, env []string, name string, args ...string) (string, error) {
	if err := ensureRight(a, serviceLogon); err != nil {
		return "", err
	}
	pw, err := newPassword(a)
	if err != nil {
		return "", err
	}
	token, err := logonService(a.Name, pw)
	if err != nil {
		return "", fmt.Errorf("sign in as %s for setup: %w", a.Name, err)
	}
	defer token.Close()

	outDir := filepath.Join(stateDir(), "run-"+strings.TrimSuffix(base64.RawURLEncoding.EncodeToString([]byte(a.Name+time.Now().Format("150405.000"))), "="))
	if err := createProtected(outDir, "(A;OICI;"+maskModify+";;;"+a.SID+")"); err != nil {
		return "", err
	}
	defer os.RemoveAll(outDir)
	outFile := filepath.Join(outDir, "out.txt")

	if !filepath.IsAbs(name) {
		name = filepath.Join(dir, name)
	}
	line := `"` + name + `"`
	for _, arg := range append(args, ">", outFile) {
		if strings.ContainsAny(arg, "\"%\r\n\x00") {
			return "", fmt.Errorf("refusing an argument cmd.exe would reinterpret: %q", arg)
		}
		if arg == ">" {
			line += " >"
			continue
		}
		line += ` "` + arg + `"`
	}
	root := os.Getenv("SystemRoot")
	if root == "" {
		root = `C:\Windows`
	}
	cmdline := `"` + filepath.Join(root, `System32\cmd.exe`) + `" /d /s /c "` + line + ` 2>&1"`
	if n := len(utf16.Encode([]rune(cmdline))); n > 1024 { // CreateProcessWithTokenW's limit; beyond it Windows only says "parameter is incorrect"
		return "", fmt.Errorf("the command for %s is longer than Windows allows (%d of 1024 characters)", filepath.Base(name), n)
	}
	vars := append([]string{"SystemRoot=" + root, "SystemDrive=" + filepath.VolumeName(root), "windir=" + root,
		"ComSpec=" + filepath.Join(root, `System32\cmd.exe`), "PATHEXT=.COM;.EXE;.BAT;.CMD",
		"PATH=" + filepath.Join(root, "System32") + ";" + root + ";" + filepath.Join(root, `System32\WindowsPowerShell\v1.0`),
		"TEMP=" + outDir, "TMP=" + outDir, "USERNAME=" + a.Name}, env...)
	block := []uint16{}
	for _, v := range vars {
		block = append(block, windows.StringToUTF16(v)...)
	}
	block = append(block, 0)

	logon, err := logonSID(token)
	if err != nil {
		return "", err
	}
	desktop, closeDesktop, err := privateDesktop(logon)
	if err != nil {
		return "", fmt.Errorf("prepare a private desktop for %s: %w", a.Name, err)
	}
	defer closeDesktop()
	si := windows.StartupInfo{Flags: windows.STARTF_USESHOWWINDOW, ShowWindow: windows.SW_HIDE}
	si.Desktop, _ = windows.UTF16PtrFromString(desktop)
	si.Cb = uint32(unsafe.Sizeof(si))
	var pi windows.ProcessInformation
	if err := createProcessWithToken(token, cmdline, dir, block, &si, &pi); err != nil {
		return "", fmt.Errorf("start %s as %s: %w", filepath.Base(name), a.Name, err)
	}
	defer windows.CloseHandle(pi.Process)
	windows.CloseHandle(pi.Thread)
	for {
		ev, err := windows.WaitForSingleObject(pi.Process, 250)
		if err != nil {
			return "", err
		}
		if ev == windows.WAIT_OBJECT_0 {
			break
		}
		if ctx.Err() != nil {
			_ = windows.TerminateProcess(pi.Process, 1)
			return "", ctx.Err()
		}
	}
	var code uint32
	if err := windows.GetExitCodeProcess(pi.Process, &code); err != nil {
		return "", err
	}
	out := readRegular(outFile, 1<<20)
	if code != 0 {
		return out, fmt.Errorf("exit status %d", code)
	}
	return out, nil
}

// readRegular reads at most limit bytes from the end of a regular file; links
// and junctions are not followed.
func readRegular(path string, limit int64) string {
	info, err := os.Lstat(path)
	if err != nil || !info.Mode().IsRegular() {
		return ""
	}
	f, err := os.Open(path)
	if err != nil {
		return ""
	}
	defer f.Close()
	if info.Size() > limit {
		_, _ = f.Seek(-limit, io.SeekEnd)
	}
	data, _ := io.ReadAll(io.LimitReader(f, limit))
	return string(data)
}

// pinToolCache names the runner's own tool cache in its .env, which the runner
// reads at start. A service inherits the machine's environment, and a
// RUNNER_TOOL_CACHE set there (GitHub's images set one) would hide the
// toolchains the manager installed.
func pinToolCache(r *Record, a Account) error {
	path := filepath.Join(InstallDir(r.Request.Name), ".env")
	var lines []string
	for _, l := range strings.Split(readRegular(path, envFileLimit), "\n") {
		if l = strings.TrimRight(l, "\r"); l != "" && !strings.HasPrefix(strings.ToUpper(l), "RUNNER_TOOL_CACHE=") {
			lines = append(lines, l)
		}
	}
	lines = append(lines, "RUNNER_TOOL_CACHE="+toolCache(r))
	_ = os.Remove(path) // never write through a link the runner user left
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return err
	}
	_, werr := f.WriteString(strings.Join(lines, "\r\n") + "\r\n")
	return errors.Join(werr, f.Close(), giveTo(path, a))
}

func (windowsHost) InstallService(r *Record, a Account) error {
	if err := ensureRight(a, serviceLogon); err != nil {
		return err
	}
	pw, err := newPassword(a)
	if err != nil {
		return err
	}
	if err := runnerEventSource(); err != nil {
		return err
	}
	if err := pinToolCache(r, a); err != nil {
		return fmt.Errorf("set the runner's tool cache: %w", err)
	}
	m, err := mgr.Connect()
	if err != nil {
		return err
	}
	defer m.Disconnect()
	name := ServiceName(r.Request.Name)
	cfg := serviceConfig(r, a, pw)
	s, err := m.OpenService(name)
	if err == nil {
		err = s.UpdateConfig(cfg)
	} else {
		s, err = m.CreateService(name, filepath.Join(InstallDir(r.Request.Name), "bin", "RunnerService.exe"), cfg)
	}
	if err != nil {
		return err
	}
	defer s.Close()
	_ = s.SetRecoveryActions([]mgr.RecoveryAction{{Type: mgr.ServiceRestart, Delay: time.Minute}, {Type: mgr.ServiceRestart, Delay: time.Minute}}, 86400)
	if err := s.Start(); err != nil && !errors.Is(err, windows.ERROR_SERVICE_ALREADY_RUNNING) {
		return err
	}
	return nil
}

// serviceConfig is the runner service's configuration, complete for
// UpdateConfig too: only CreateService fills in a missing service type.
func serviceConfig(r *Record, a Account, pw string) mgr.Config {
	cfg := mgr.Config{
		ServiceType:      windows.SERVICE_WIN32_OWN_PROCESS,
		DisplayName:      "GitHub Actions runner " + r.Request.Name,
		Description:      "Self-hosted GitHub Actions runner managed by GitHub Runner Manager",
		StartType:        mgr.StartManual,
		ServiceStartName: `.\` + a.Name,
		Password:         pw,
		BinaryPathName:   `"` + filepath.Join(InstallDir(r.Request.Name), "bin", "RunnerService.exe") + `"`,
	}
	if r.Request.StartAtBoot {
		cfg.StartType = mgr.StartAutomatic
	}
	return cfg
}

// runnerEventSource registers the Application event source RunnerService.exe
// logs to, as the runner's own "RunnerService.exe init" does. Without it the
// service starts but its first log call fails, so the listener never runs.
// Registered here rather than by running that file: the runner account can
// change it, and this process is an administrator.
func runnerEventSource() error {
	const source = "ActionsRunnerService"
	k, err := registry.OpenKey(registry.LOCAL_MACHINE, `SYSTEM\CurrentControlSet\Services\EventLog\Application\`+source, registry.QUERY_VALUE)
	if err == nil {
		return k.Close()
	}
	if err := eventlog.InstallAsEventCreate(source, eventlog.Error|eventlog.Warning|eventlog.Info); err != nil {
		return fmt.Errorf("registering the runner service's event log source: %w", err)
	}
	return nil
}

// stopService stops s and waits. A service that is still starting refuses the
// stop control, so it is sent again until accepted.
func stopService(s *mgr.Service) error {
	sent := false
	for range 120 {
		st, err := s.Query()
		if err != nil || st.State == svc.Stopped {
			return err
		}
		if !sent {
			_, err = s.Control(svc.Stop)
			switch {
			case err == nil, errors.Is(err, windows.ERROR_SERVICE_NOT_ACTIVE):
				sent = true
			case !errors.Is(err, windows.ERROR_INVALID_SERVICE_CONTROL) && !errors.Is(err, windows.ERROR_SERVICE_CANNOT_ACCEPT_CTRL):
				return err
			}
		}
		time.Sleep(250 * time.Millisecond)
	}
	return errors.New("the runner service did not stop within 30 seconds")
}

func (windowsHost) RemoveService(name string) error {
	m, err := mgr.Connect()
	if err != nil {
		return err
	}
	defer m.Disconnect()
	s, err := m.OpenService(name)
	if errors.Is(err, windows.ERROR_SERVICE_DOES_NOT_EXIST) {
		return nil
	}
	if err != nil {
		return err
	}
	defer s.Close()
	if err := stopService(s); err != nil {
		return err
	}
	return s.Delete()
}

func (windowsHost) ControlService(name, action string) error {
	m, err := mgr.Connect()
	if err != nil {
		return err
	}
	defer m.Disconnect()
	s, err := m.OpenService(name)
	if err != nil {
		return errors.New("the runner service is not installed; use repair")
	}
	defer s.Close()
	switch action {
	case "start":
		return s.Start()
	case "stop":
		return stopService(s)
	case "restart":
		if err := stopService(s); err != nil {
			return err
		}
		return s.Start()
	case "enable", "disable":
		c, err := s.Config()
		if err != nil {
			return err
		}
		c.StartType = mgr.StartManual
		if action == "enable" {
			c.StartType = mgr.StartAutomatic
		}
		return s.UpdateConfig(c)
	}
	return errors.New("unknown service action")
}

// ServiceState reads a service with query rights only, so it works without
// administrator rights.
func (windowsHost) ServiceState(name string) (ServiceState, error) {
	scm, err := windows.OpenSCManager(nil, nil, windows.SC_MANAGER_CONNECT)
	if err != nil {
		return ServiceState{}, err
	}
	defer windows.CloseServiceHandle(scm)
	n, _ := windows.UTF16PtrFromString(name)
	h, err := windows.OpenService(scm, n, windows.SERVICE_QUERY_STATUS|windows.SERVICE_QUERY_CONFIG)
	if errors.Is(err, windows.ERROR_SERVICE_DOES_NOT_EXIST) {
		return ServiceState{}, nil
	}
	if err != nil {
		return ServiceState{}, err
	}
	s := &mgr.Service{Name: name, Handle: h}
	defer s.Close()
	st, err := s.Query()
	if err != nil {
		return ServiceState{}, err
	}
	c, err := s.Config()
	if err != nil {
		return ServiceState{}, err
	}
	return ServiceState{Installed: true, Running: st.State == svc.Running || st.State == svc.StartPending, StartAtBoot: c.StartType == mgr.StartAutomatic}, nil
}

// Busy looks for this runner's job worker: a Runner.Worker.exe started from
// the runner's own folder, so runners sharing an account are told apart.
func (windowsHost) Busy(r *Record, _ Account) (bool, error) {
	snap, err := windows.CreateToolhelp32Snapshot(windows.TH32CS_SNAPPROCESS, 0)
	if err != nil {
		return false, err
	}
	defer windows.CloseHandle(snap)
	var e windows.ProcessEntry32
	e.Size = uint32(unsafe.Sizeof(e))
	dir := InstallDir(r.Request.Name)
	for err = windows.Process32First(snap, &e); err == nil; err = windows.Process32Next(snap, &e) {
		if !strings.EqualFold(windows.UTF16ToString(e.ExeFile[:]), "Runner.Worker.exe") {
			continue
		}
		p, err := windows.OpenProcess(windows.PROCESS_QUERY_LIMITED_INFORMATION, false, e.ProcessID)
		if err != nil {
			return false, fmt.Errorf("a job worker could not be inspected: %w", err)
		}
		var buf [windows.MAX_LONG_PATH]uint16
		n := uint32(len(buf))
		err = windows.QueryFullProcessImageName(p, 0, &buf[0], &n)
		windows.CloseHandle(p)
		if err != nil {
			return false, err
		}
		if within(windows.UTF16ToString(buf[:n]), dir) {
			return true, nil
		}
	}
	if errors.Is(err, windows.ERROR_NO_MORE_FILES) {
		return false, nil
	}
	return false, err
}

func (windowsHost) Logs(r *Record, lines int) (string, error) {
	matches, _ := filepath.Glob(filepath.Join(InstallDir(r.Request.Name), "_diag", "Runner_*.log"))
	if len(matches) == 0 {
		return "No runner diagnostic log yet.", nil
	}
	newest := matches[len(matches)-1]
	return "--- " + filepath.Base(newest) + " ---\n" + lastLines(readRegular(newest, 4<<20), lines), nil
}
