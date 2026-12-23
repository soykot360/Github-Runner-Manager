//go:build windows

package runners

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"os"
	"os/user"
	"path/filepath"
	"strings"
	"testing"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/svc/mgr"
)

func TestDACLParts(t *testing.T) {
	flags, aces := daclParts("O:BAG:SYD:PAI(A;OICI;FA;;;SY)(A;OICIID;0x1200a9;;;S-1-5-21-1-2-3-1001)S:AI(AU;SA;FA;;;WD)")
	if flags != "PAI" || len(aces) != 2 {
		t.Fatalf("flags %q aces %q", flags, aces)
	}
	if !inherited(aces[1]) || inherited(aces[0]) {
		t.Fatal("inherited flag misread")
	}
	mine, others := aclFor(aces, "s-1-5-21-1-2-3-1001")
	if len(mine) != 1 || len(others) != 1 {
		t.Fatalf("mine %q others %q", mine, others)
	}
	if _, aces := daclParts("D:P"); aces != nil {
		t.Fatal("an empty DACL has no entries")
	}
}

func TestWindowsPathRules(t *testing.T) {
	for _, bad := range []string{`relative\dir`, `\\server\share\x`, `\\?\C:\x`, `C:\data:stream`, `C:\a\..\b`, `C:\100%`, `C:\`,
		filepath.Join(os.Getenv("SystemRoot"), "Temp"), Base, filepath.Join(Base, "work")} {
		if checkPathSyntax(bad) == nil {
			t.Errorf("%s accepted", bad)
		}
	}
	for _, good := range []string{`C:\work\builds`, `D:\cache`} {
		if err := checkPathSyntax(good); err != nil {
			t.Errorf("%s refused: %v", good, err)
		}
	}
	if !within(`c:\WORK\builds\x`, `C:\work\builds`) || within(`C:\work\builds2`, `C:\work\builds`) {
		t.Fatal("within must ignore case and respect folder boundaries")
	}
}

// TestWindowsHostAccount changes the machine: it creates and deletes a local
// account. It runs on disposable CI machines only (GHRM_WINDOWS_HOST_TEST=1).
func TestWindowsHostAccount(t *testing.T) {
	if os.Getenv("GHRM_WINDOWS_HOST_TEST") != "1" || !privileged() {
		t.Skip("set GHRM_WINDOWS_HOST_TEST=1 and run elevated on a disposable machine")
	}
	h := windowsHost{}
	b := make([]byte, 4)
	_, _ = rand.Read(b)
	name := "ghrmt" + hex.EncodeToString(b)
	a, err := h.CreateUser(name, "")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if err := h.DeleteUser(a); err != nil {
			t.Error(err)
		}
		if _, ok, _ := h.LookupUser(name); ok {
			t.Error("the account survived DeleteUser")
		}
	})
	if a.Admin || a.SID == "" || a.UID <= 0 {
		t.Fatalf("unexpected account %+v", a)
	}
	if p := h.UserProblems(context.Background(), a); len(p) != 0 {
		t.Fatalf("a created account must pass the restricted checks: %v", p)
	}

	old := Base
	Base = filepath.Join(t.TempDir(), "ghrm")
	t.Cleanup(func() { Base = old })
	if err := ensureStateDir(); err != nil {
		t.Fatal(err)
	}
	if h.CanAccess(context.Background(), a, Base, "write") {
		t.Fatal("runner accounts must not write the manager's folder")
	}

	// The service sign-in right is recorded before it is added and taken back
	// only when the manager added it.
	sid, err := windows.StringToSid(a.SID)
	if err != nil {
		t.Fatal(err)
	}
	hasLogon := func() bool { r, err := accountRights(sid); return err == nil && r[serviceLogon] }
	if hasLogon() {
		t.Fatal("a new runner account must not start with the service sign-in right")
	}
	for range 2 {
		if err := ensureRight(a, serviceLogon); err != nil {
			t.Fatal(err)
		}
	}
	if added, err := loadAddedRights(name); err != nil || len(added) != 1 || added[0] != serviceLogon || !hasLogon() {
		t.Fatalf("added right not recorded once: %v %v", added, err)
	}
	if err := h.ReleaseRights(a); err != nil || hasLogon() {
		t.Fatalf("release left the right the manager added: %v", err)
	}
	if added, _ := loadAddedRights(name); added != nil {
		t.Fatalf("release kept its record: %v", added)
	}
	if err := setRights(sid, true, serviceLogon); err != nil { // the user had it before setup
		t.Fatal(err)
	}
	if err := ensureRight(a, serviceLogon); err != nil {
		t.Fatal(err)
	}
	if err := h.ReleaseRights(a); err != nil || !hasLogon() {
		t.Fatalf("a right that predates setup was revoked: %v", err)
	}
	if err := setRights(sid, false, serviceLogon); err != nil {
		t.Fatal(err)
	}

	shared := filepath.Join(t.TempDir(), "shared")
	if err := os.Mkdir(shared, 0o755); err != nil {
		t.Fatal(err)
	}
	snap, err := h.SnapshotACL(shared, a, true)
	if err != nil {
		t.Fatal(err)
	}
	if h.CanAccess(context.Background(), a, shared, "write") {
		t.Skip("the temp folder is already writable by every user; grant checks need a private folder")
	}
	if err := h.Grant(shared, a, "write", snap); err != nil {
		t.Fatal(err)
	}
	if !h.CanAccess(context.Background(), a, shared, "write") {
		t.Fatal("write grant not effective")
	}
	if err := h.RestoreACL(shared, a, snap); err != nil {
		t.Fatal(err)
	}
	if h.CanAccess(context.Background(), a, shared, "write") {
		t.Fatal("restore left write access behind")
	}

	work := filepath.Join(Base, "work")
	if err := os.Mkdir(work, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := giveTo(work, a); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(work, "who.cmd"), []byte("@echo user=%USERNAME% token=%GHRM_T%\r\n@whoami\r\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Minute) // four scripts take seconds; each took 20 or more when PowerShell searched its modules
	defer cancel()
	out, err := h.RunAs(ctx, a, work, []string{"GHRM_T=passed"}, "who.cmd", "arg one")
	if err != nil {
		t.Fatalf("%v: %s", err, out)
	}
	if !strings.Contains(strings.ToLower(out), strings.ToLower(`\`+name)) || !strings.Contains(out, "token=passed") {
		t.Fatalf("RunAs did not run as %s with the given environment: %q", name, out)
	}
	if _, err := h.RunAs(ctx, a, work, nil, "who.cmd", "a&b%PATH%"); err == nil {
		t.Fatal("an argument cmd.exe would expand must be refused")
	}
	// Toolchains: the script makes the cache folder it links into, and is
	// longer than a Windows command line may be.
	store := filepath.Join(Base, "store") // readable by runner accounts, like the real store
	if err := os.Mkdir(store, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(store, "node.txt"), []byte("node"), 0o644); err != nil {
		t.Fatal(err)
	}
	dst := filepath.Join(work, "_tool", "node", "24.0.0", "x64")
	if out, err := runAsScript(ctx, h, a, "link", dst, store); err != nil {
		t.Fatalf("link: %v: %s", err, out)
	}
	if info, err := os.Lstat(dst); err != nil || info.Mode()&os.ModeIrregular == 0 && info.Mode()&os.ModeSymlink == 0 {
		t.Fatalf("no junction at %s: %v %v", dst, info, err)
	}
	if _, err := os.Stat(dst + ".complete"); err != nil {
		t.Fatal(err)
	}
	if out, err := runAsScript(ctx, h, a, "remove", dst, ""); err != nil {
		t.Fatalf("remove: %v: %s", err, out)
	}
	if _, err := os.Lstat(dst); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("junction left: %v", err)
	}
	if _, err := os.Stat(dst + ".complete"); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("remove left the completion marker: %v", err)
	}
	if _, err := os.Stat(filepath.Join(store, "node.txt")); err != nil {
		t.Fatalf("removing the link deleted the shared copy: %v", err)
	}
	if out, err := runAsScript(ctx, h, a, "copy", dst, store); err != nil {
		t.Fatalf("copy: %v: %s", err, out)
	}
	if info, err := os.Lstat(filepath.Join(dst, "node.txt")); err != nil || !info.Mode().IsRegular() {
		t.Fatalf("copy did not copy the toolchain: %v %v", info, err)
	}
	if out, err := runAsScript(ctx, h, a, "remove", dst, ""); err != nil {
		t.Fatalf("remove copy: %v: %s", err, out)
	}
	for _, p := range []string{dst, dst + ".complete"} {
		if _, err := os.Lstat(p); !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("remove left %s: %v", p, err)
		}
	}
	if _, err := os.Stat(filepath.Join(store, "node.txt")); err != nil {
		t.Fatalf("removing the copy deleted the shared copy: %v", err)
	}
	// The runner's .env names its own tool cache, keeping the other settings.
	rec := &Record{Request: Request{Name: "envtest"}}
	if err := os.MkdirAll(InstallDir(rec.Request.Name), 0o755); err != nil {
		t.Fatal(err)
	}
	env := filepath.Join(InstallDir(rec.Request.Name), ".env")
	if err := os.WriteFile(env, []byte("LANG=C\r\nrunner_tool_cache=C:\\hostedtoolcache\r\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if err := pinToolCache(rec, a); err != nil {
			t.Fatal(err)
		}
	}
	if got, _ := os.ReadFile(env); string(got) != "LANG=C\r\nRUNNER_TOOL_CACHE="+toolCache(rec)+"\r\n" {
		t.Fatalf(".env is %q", got)
	}
	// Removal force-unloads the account's hives: not loaded, and loaded with a
	// key held open, as the service manager leaves a stopped runner's profile.
	if err := unloadHives(a.SID); err != nil {
		t.Fatalf("no hive loaded: %v", err)
	}
	held := loadProfile(t, a)
	if err := unloadHives(a.SID); err != nil {
		t.Fatalf("held hive: %v", err)
	}
	windows.RegCloseKey(held)
	for _, hive := range []string{a.SID, a.SID + "_Classes"} {
		var k windows.Handle
		p, _ := windows.UTF16PtrFromString(hive)
		if err := windows.RegOpenKeyEx(windows.HKEY_USERS, p, 0, windows.KEY_READ, &k); err == nil {
			windows.RegCloseKey(k)
			t.Fatalf("HKU\\%s is still loaded", hive)
		}
	}
	if busy, err := h.Busy(&Record{Request: Request{Name: "none"}}, a); err != nil || busy {
		t.Fatalf("busy %v %v", busy, err)
	}
}

// loadProfile loads an account's profile as the service manager does for a
// runner service, and returns a key held open in its hive.
func loadProfile(t *testing.T, a Account) windows.Handle {
	t.Helper()
	pw, err := newPassword(a)
	if err != nil {
		t.Fatal(err)
	}
	token, err := logonService(a.Name, pw)
	if err != nil {
		t.Fatal(err)
	}
	defer token.Close()
	name, _ := windows.UTF16PtrFromString(a.Name)
	info := struct {
		Size, Flags                                        uint32
		UserName, ProfilePath, DefaultPath, Server, Policy *uint16
		Profile                                            windows.Handle
	}{Flags: 1, UserName: name} // PROFILEINFOW, PI_NOUI
	info.Size = uint32(unsafe.Sizeof(info))
	if r, _, err := userenv.NewProc("LoadUserProfileW").Call(uintptr(token), uintptr(unsafe.Pointer(&info))); r == 0 {
		t.Fatalf("LoadUserProfile: %v", err)
	}
	var k windows.Handle
	p, _ := windows.UTF16PtrFromString(a.SID + `\Software`)
	if err := windows.RegOpenKeyEx(windows.HKEY_USERS, p, 0, windows.KEY_READ, &k); err != nil {
		t.Fatalf("the loaded profile has no Software key: %v", err)
	}
	// The profile handle is left open on purpose: it holds the hive too.
	return k
}

// Update, rollback and repair reinstall an existing service: the same
// configuration must be accepted by UpdateConfig, not only CreateService.
func TestWindowsServiceConfigUpdatesAnExistingService(t *testing.T) {
	if os.Getenv("GHRM_WINDOWS_HOST_TEST") != "1" || !privileged() {
		t.Skip("set GHRM_WINDOWS_HOST_TEST=1 and run elevated on a disposable machine")
	}
	h := windowsHost{}
	b := make([]byte, 4)
	_, _ = rand.Read(b)
	name := "ghrmt" + hex.EncodeToString(b)
	a, err := h.CreateUser(name, "")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = h.DeleteUser(a) })
	pw, err := newPassword(a)
	if err != nil {
		t.Fatal(err)
	}
	m, err := mgr.Connect()
	if err != nil {
		t.Fatal(err)
	}
	defer m.Disconnect()
	rec := &Record{Request: Request{Name: name}}
	s, err := m.CreateService(ServiceName(name), filepath.Join(InstallDir(name), "bin", "RunnerService.exe"), serviceConfig(rec, a, pw))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Delete(); s.Close() })
	rec.Request.StartAtBoot = true
	if err := s.UpdateConfig(serviceConfig(rec, a, pw)); err != nil {
		t.Fatalf("updating the existing service: %v", err)
	}
	if c, err := s.Config(); err != nil || c.StartType != mgr.StartAutomatic || c.ServiceType != windows.SERVICE_WIN32_OWN_PROCESS {
		t.Fatalf("config after update %+v (%v)", c, err)
	}
}

// The role check looks up the requester by the name os/user gives, which is
// qualified (MACHINE\name): an administrator must still be found as one.
func TestWindowsLookupUserAcceptsQualifiedName(t *testing.T) {
	u, err := user.Current()
	if err != nil {
		t.Fatal(err)
	}
	a, ok, err := windowsHost{}.LookupUser(u.Username)
	if err != nil || !ok || a.SID != u.Uid {
		t.Fatalf("%s: %+v %v %v", u.Username, a, ok, err)
	}
}
