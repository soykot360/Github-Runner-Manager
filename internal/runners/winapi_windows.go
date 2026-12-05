//go:build windows

package runners

import (
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"sync"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
)

// Windows APIs that golang.org/x/sys/windows does not wrap.
var (
	advapi32 = windows.NewLazySystemDLL("advapi32.dll")
	netapi32 = windows.NewLazySystemDLL("netapi32.dll")
	userenv  = windows.NewLazySystemDLL("userenv.dll")
	shell32  = windows.NewLazySystemDLL("shell32.dll")
	authz    = windows.NewLazySystemDLL("authz.dll")
	user32   = windows.NewLazySystemDLL("user32.dll")
	ntdll    = windows.NewLazySystemDLL("ntdll.dll")

	procLogonUserW                = advapi32.NewProc("LogonUserW")
	procCreateProcessWithTokenW   = advapi32.NewProc("CreateProcessWithTokenW")
	procLsaOpenPolicy             = advapi32.NewProc("LsaOpenPolicy")
	procLsaClose                  = advapi32.NewProc("LsaClose")
	procLsaAddAccountRights       = advapi32.NewProc("LsaAddAccountRights")
	procLsaRemoveAccountRights    = advapi32.NewProc("LsaRemoveAccountRights")
	procLsaEnumerateAccountRights = advapi32.NewProc("LsaEnumerateAccountRights")
	procLsaFreeMemory             = advapi32.NewProc("LsaFreeMemory")
	procLsaNtStatusToWinError     = advapi32.NewProc("LsaNtStatusToWinError")
	procNetUserAdd                = netapi32.NewProc("NetUserAdd")
	procNetUserDel                = netapi32.NewProc("NetUserDel")
	procNetUserSetInfo            = netapi32.NewProc("NetUserSetInfo")
	procDeleteProfileW            = userenv.NewProc("DeleteProfileW")
	procShellExecuteExW           = shell32.NewProc("ShellExecuteExW")
	procAuthzInitRM               = authz.NewProc("AuthzInitializeResourceManager")
	procAuthzInitFromSid          = authz.NewProc("AuthzInitializeContextFromSid")
	procAuthzAccessCheck          = authz.NewProc("AuthzAccessCheck")
	procAuthzFreeContext          = authz.NewProc("AuthzFreeContext")
	procAuthzFreeRM               = authz.NewProc("AuthzFreeResourceManager")
	procCreateWindowStationW      = user32.NewProc("CreateWindowStationW")
	procGetProcessWindowStation   = user32.NewProc("GetProcessWindowStation")
	procSetProcessWindowStation   = user32.NewProc("SetProcessWindowStation")
	procCloseWindowStation        = user32.NewProc("CloseWindowStation")
	procCreateDesktopW            = user32.NewProc("CreateDesktopW")
	procCloseDesktop              = user32.NewProc("CloseDesktop")
	procNtUnloadKey2              = ntdll.NewProc("NtUnloadKey2")
)

// logonSID returns the SID of the logon session a token belongs to.
func logonSID(token windows.Token) (string, error) {
	groups, err := token.GetTokenGroups()
	if err != nil {
		return "", err
	}
	for _, g := range groups.AllGroups() {
		if g.Attributes&windows.SE_GROUP_LOGON_ID == windows.SE_GROUP_LOGON_ID {
			return g.Sid.String(), nil
		}
	}
	return "", errors.New("the token has no logon session SID")
}

// The desktop is created on the process's window station, so switching it
// briefly must not overlap another switch.
var desktopMu sync.Mutex

// privateDesktop creates a window station and desktop that only SYSTEM,
// administrators and one logon session may use. A program started as a runner
// account hangs while initializing without one, and the signed-in user's own
// desktop must not be shared: runner jobs can change the scripts that run there,
// which would let them drive that user's windows. Returns the lpDesktop value
// and a function that closes both.
func privateDesktop(logon string) (string, func(), error) {
	sd, err := windows.SecurityDescriptorFromString("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;" + logon + ")")
	if err != nil {
		return "", nil, err
	}
	sa := windows.SecurityAttributes{SecurityDescriptor: sd}
	sa.Length = uint32(unsafe.Sizeof(sa))
	b := make([]byte, 8)
	if _, err := rand.Read(b); err != nil {
		return "", nil, err
	}
	name := "ghrm-" + hex.EncodeToString(b)
	n, _ := windows.UTF16PtrFromString(name)
	const winstaAllAccess, createOnly = 0x37F, 1
	ws, _, err := procCreateWindowStationW.Call(uintptr(unsafe.Pointer(n)), createOnly, winstaAllAccess, uintptr(unsafe.Pointer(&sa)))
	if ws == 0 {
		return "", nil, err
	}
	desktopMu.Lock()
	defer desktopMu.Unlock()
	old, _, err := procGetProcessWindowStation.Call()
	if old == 0 {
		procCloseWindowStation.Call(ws)
		return "", nil, err
	}
	if r, _, err := procSetProcessWindowStation.Call(ws); r == 0 {
		procCloseWindowStation.Call(ws)
		return "", nil, err
	}
	d, _ := windows.UTF16PtrFromString("default")
	const desktopAllAccess = 0x1FF | windows.STANDARD_RIGHTS_REQUIRED
	desk, _, derr := procCreateDesktopW.Call(uintptr(unsafe.Pointer(d)), 0, 0, 0, desktopAllAccess, uintptr(unsafe.Pointer(&sa)))
	if r, _, err := procSetProcessWindowStation.Call(old); r == 0 {
		if desk != 0 {
			procCloseDesktop.Call(desk)
		}
		return "", nil, errors.Join(errors.New("restore the window station"), err)
	}
	if desk == 0 {
		procCloseWindowStation.Call(ws)
		return "", nil, derr
	}
	return name + `\default`, func() {
		procCloseDesktop.Call(desk)
		procCloseWindowStation.Call(ws)
	}, nil
}

type lsaUnicodeString struct {
	Length, MaximumLength uint16
	Buffer                *uint16
}

type lsaObjectAttributes struct {
	Length                   uint32
	RootDirectory            windows.Handle
	ObjectName               *lsaUnicodeString
	Attributes               uint32
	SecurityDescriptor       uintptr
	SecurityQualityOfService uintptr
}

func lsaString(s string) lsaUnicodeString {
	p, _ := windows.UTF16PtrFromString(s)
	n := uint16(len(windows.StringToUTF16(s))-1) * 2
	return lsaUnicodeString{Length: n, MaximumLength: n + 2, Buffer: p}
}

func lsaError(status uintptr) error {
	if status == 0 {
		return nil
	}
	code, _, _ := procLsaNtStatusToWinError.Call(status)
	return windows.Errno(code)
}

const (
	policyLookupNames      = 0x00000800
	policyCreateAccount    = 0x00000010
	statusObjectNotFound   = 0xC0000034
	logon32LogonService    = 5
	logon32ProviderDefault = 0
)

func withPolicy(fn func(policy uintptr) error) error {
	var attrs lsaObjectAttributes
	attrs.Length = uint32(unsafe.Sizeof(attrs))
	var policy uintptr
	st, _, _ := procLsaOpenPolicy.Call(0, uintptr(unsafe.Pointer(&attrs)), policyLookupNames|policyCreateAccount, uintptr(unsafe.Pointer(&policy)))
	if err := lsaError(st); err != nil {
		return err
	}
	defer procLsaClose.Call(policy)
	return fn(policy)
}

// setRights adds or removes LSA account rights such as SeServiceLogonRight.
func setRights(sid *windows.SID, add bool, rights ...string) error {
	strs := make([]lsaUnicodeString, len(rights))
	for i, r := range rights {
		strs[i] = lsaString(r)
	}
	return withPolicy(func(policy uintptr) error {
		var st uintptr
		if add {
			st, _, _ = procLsaAddAccountRights.Call(policy, uintptr(unsafe.Pointer(sid)), uintptr(unsafe.Pointer(&strs[0])), uintptr(len(strs)))
		} else {
			st, _, _ = procLsaRemoveAccountRights.Call(policy, uintptr(unsafe.Pointer(sid)), 0, uintptr(unsafe.Pointer(&strs[0])), uintptr(len(strs)))
		}
		if !add && st == statusObjectNotFound {
			return nil
		}
		return lsaError(st)
	})
}

// removeAllRights drops every LSA right of an account about to be deleted.
func removeAllRights(sid *windows.SID) error {
	return withPolicy(func(policy uintptr) error {
		st, _, _ := procLsaRemoveAccountRights.Call(policy, uintptr(unsafe.Pointer(sid)), 1, 0, 0)
		if st == statusObjectNotFound {
			return nil
		}
		return lsaError(st)
	})
}

// accountRights lists an account's LSA rights.
func accountRights(sid *windows.SID) (map[string]bool, error) {
	out := map[string]bool{}
	err := withPolicy(func(policy uintptr) error {
		var list *lsaUnicodeString
		var n uint32
		st, _, _ := procLsaEnumerateAccountRights.Call(policy, uintptr(unsafe.Pointer(sid)), uintptr(unsafe.Pointer(&list)), uintptr(unsafe.Pointer(&n)))
		if st == statusObjectNotFound {
			return nil
		}
		if err := lsaError(st); err != nil {
			return err
		}
		defer procLsaFreeMemory.Call(uintptr(unsafe.Pointer(list)))
		for _, s := range unsafe.Slice(list, n) {
			out[windows.UTF16ToString(unsafe.Slice(s.Buffer, s.Length/2))] = true
		}
		return nil
	})
	return out, err
}

type userInfo1 struct {
	Name, Password    *uint16
	PasswordAge, Priv uint32
	HomeDir, Comment  *uint16
	Flags             uint32
	ScriptPath        *uint16
}

const (
	userPrivUser       = 1
	ufScript           = 0x0001
	ufDontExpirePasswd = 0x10000
	ufPasswdCantChange = 0x0040
	nerrSuccess        = 0
)

func netError(code uintptr) error {
	if code == nerrSuccess {
		return nil
	}
	return windows.Errno(code)
}

func netUserAdd(name, password, comment string) error {
	n, _ := windows.UTF16PtrFromString(name)
	p, _ := windows.UTF16PtrFromString(password)
	c, _ := windows.UTF16PtrFromString(comment)
	info := userInfo1{Name: n, Password: p, Priv: userPrivUser, Comment: c, Flags: ufScript | ufDontExpirePasswd | ufPasswdCantChange}
	r, _, _ := procNetUserAdd.Call(0, 1, uintptr(unsafe.Pointer(&info)), 0)
	return netError(r)
}

func netUserDel(name string) error {
	n, _ := windows.UTF16PtrFromString(name)
	r, _, _ := procNetUserDel.Call(0, uintptr(unsafe.Pointer(n)))
	if windows.Errno(r) == 2221 { // NERR_UserNotFound
		return nil
	}
	return netError(r)
}

func netUserSetPassword(name, password string) error {
	n, _ := windows.UTF16PtrFromString(name)
	p, _ := windows.UTF16PtrFromString(password)
	info := struct{ Password *uint16 }{p} // USER_INFO_1003
	r, _, _ := procNetUserSetInfo.Call(0, uintptr(unsafe.Pointer(n)), 1003, uintptr(unsafe.Pointer(&info)), 0)
	return netError(r)
}

func deleteProfile(sid string) error {
	s, _ := windows.UTF16PtrFromString(sid)
	for try := 0; ; try++ {
		r, _, err := procDeleteProfileW.Call(uintptr(unsafe.Pointer(s)), 0, 0)
		switch {
		case r != 0, errors.Is(err, windows.ERROR_FILE_NOT_FOUND), errors.Is(err, windows.ERROR_PATH_NOT_FOUND):
			return nil
		case errors.Is(err, windows.ERROR_SHARING_VIOLATION) && try < 60:
			if try == 0 {
				// The service manager loads a service account's profile and
				// leaves it loaded after the service stops, its keys held by
				// system services for 20 minutes or more.
				if err := unloadHives(sid); err != nil {
					return err
				}
			}
			time.Sleep(time.Second)
		default:
			return err
		}
	}
}

func logonService(name, password string) (windows.Token, error) {
	n, _ := windows.UTF16PtrFromString(name)
	d, _ := windows.UTF16PtrFromString(".")
	p, _ := windows.UTF16PtrFromString(password)
	var token windows.Token
	r, _, err := procLogonUserW.Call(uintptr(unsafe.Pointer(n)), uintptr(unsafe.Pointer(d)), uintptr(unsafe.Pointer(p)),
		logon32LogonService, logon32ProviderDefault, uintptr(unsafe.Pointer(&token)))
	if r == 0 {
		return 0, err
	}
	return token, nil
}

func createProcessWithToken(token windows.Token, cmdline, dir string, env []uint16, si *windows.StartupInfo, pi *windows.ProcessInformation) error {
	c, _ := windows.UTF16FromString(cmdline)
	d, _ := windows.UTF16PtrFromString(dir)
	r, _, err := procCreateProcessWithTokenW.Call(uintptr(token), 0, 0, uintptr(unsafe.Pointer(&c[0])),
		windows.CREATE_UNICODE_ENVIRONMENT|windows.CREATE_NO_WINDOW, uintptr(unsafe.Pointer(&env[0])), uintptr(unsafe.Pointer(d)),
		uintptr(unsafe.Pointer(si)), uintptr(unsafe.Pointer(pi)))
	if r == 0 {
		return err
	}
	return nil
}

type shellExecuteInfo struct {
	Size          uint32
	Mask          uint32
	Hwnd          windows.Handle
	Verb          *uint16
	File          *uint16
	Parameters    *uint16
	Directory     *uint16
	Show          int32
	InstApp       windows.Handle
	IDList        uintptr
	Class         *uint16
	ClassKey      windows.Handle
	HotKey        uint32
	IconOrMonitor windows.Handle
	Process       windows.Handle
}

const (
	seeMaskNoCloseProcess = 0x00000040
	seeMaskNoAsync        = 0x00000100
	seeMaskFlagNoUI       = 0x00000400
)

// runElevated asks UAC to start exe as administrator and returns its process.
func runElevated(exe, params string) (windows.Handle, error) {
	verb, _ := windows.UTF16PtrFromString("runas")
	file, _ := windows.UTF16PtrFromString(exe)
	args, _ := windows.UTF16PtrFromString(params)
	info := shellExecuteInfo{Mask: seeMaskNoCloseProcess | seeMaskNoAsync | seeMaskFlagNoUI, Verb: verb, File: file, Parameters: args, Show: windows.SW_HIDE}
	info.Size = uint32(unsafe.Sizeof(info))
	r, _, err := procShellExecuteExW.Call(uintptr(unsafe.Pointer(&info)))
	if r == 0 {
		if errors.Is(err, windows.ERROR_CANCELLED) {
			return 0, errors.New("administrator authorization was cancelled; nothing was changed")
		}
		return 0, err
	}
	return info.Process, nil
}

type authzAccessRequest struct {
	DesiredAccess        uint32
	PrincipalSelfSid     *windows.SID
	ObjectTypeList       uintptr
	ObjectTypeListLength uint32
	OptionalArguments    uintptr
}

type authzAccessReply struct {
	ResultListLength      uint32
	GrantedAccessMask     *uint32
	SaclEvaluationResults *uint32
	Error                 *uint32
}

// effectiveAccess computes what sid may do to an object with security
// descriptor sd, including group memberships, without logging on as it.
func effectiveAccess(sid *windows.SID, sd *windows.SECURITY_DESCRIPTOR) (uint32, error) {
	var rm, ctx uintptr
	const noAudit, noCallback = 0x1, 0x0
	if r, _, err := procAuthzInitRM.Call(noAudit, 0, 0, 0, 0, uintptr(unsafe.Pointer(&rm))); r == 0 {
		return 0, err
	}
	defer procAuthzFreeRM.Call(rm)
	// The Identifier argument is a LUID passed by value; zero means none.
	if r, _, err := procAuthzInitFromSid.Call(noCallback, uintptr(unsafe.Pointer(sid)), rm, 0, 0, 0, uintptr(unsafe.Pointer(&ctx))); r == 0 {
		return 0, err
	}
	defer procAuthzFreeContext.Call(ctx)
	req := authzAccessRequest{DesiredAccess: windows.MAXIMUM_ALLOWED}
	var granted, errCode uint32
	reply := authzAccessReply{ResultListLength: 1, GrantedAccessMask: &granted, Error: &errCode}
	if r, _, err := procAuthzAccessCheck.Call(0, ctx, uintptr(unsafe.Pointer(&req)), 0, uintptr(unsafe.Pointer(sd)), 0, 0, uintptr(unsafe.Pointer(&reply)), 0); r == 0 {
		return 0, err
	}
	return granted, nil
}

const regForceUnload = 1 // REG_FORCE_UNLOAD

// unloadHives unloads an account's registry hives even while other processes
// hold keys in them, as Windows does at logoff; those keys then fail. Only for
// an account being deleted, after its runner stopped.
func unloadHives(sid string) error {
	restore, err := enablePrivileges("SeBackupPrivilege", "SeRestorePrivilege")
	if err != nil {
		return fmt.Errorf("unload the profile of %s: %w", sid, err)
	}
	defer restore()
	for _, hive := range []string{sid + "_Classes", sid} {
		// Windows answers "invalid parameter" for a hive that is not loaded,
		// as for real mistakes, so only loaded ones are unloaded.
		var k windows.Handle
		p, err := windows.UTF16PtrFromString(hive)
		if err != nil {
			return err
		}
		if err := windows.RegOpenKeyEx(windows.HKEY_USERS, p, 0, windows.KEY_READ, &k); errors.Is(err, windows.ERROR_FILE_NOT_FOUND) {
			continue
		} else if err != nil {
			return fmt.Errorf("unload the profile of %s: %w", sid, err)
		}
		windows.RegCloseKey(k)
		name, err := windows.NewNTUnicodeString(`\Registry\User\` + hive)
		if err != nil {
			return err
		}
		oa := windows.OBJECT_ATTRIBUTES{ObjectName: name, Attributes: windows.OBJ_CASE_INSENSITIVE}
		oa.Length = uint32(unsafe.Sizeof(oa))
		if r, _, _ := procNtUnloadKey2.Call(uintptr(unsafe.Pointer(&oa)), regForceUnload); r != 0 {
			return fmt.Errorf("unload the profile of %s: %w", sid, windows.NTStatus(r))
		}
	}
	return nil
}

// enablePrivileges enables privileges the process holds, and returns a
// function that puts them back as they were.
func enablePrivileges(names ...string) (func(), error) {
	var token windows.Token
	if err := windows.OpenProcessToken(windows.CurrentProcess(), windows.TOKEN_ADJUST_PRIVILEGES|windows.TOKEN_QUERY, &token); err != nil {
		return nil, err
	}
	var prev []windows.Tokenprivileges
	restore := func() {
		for i := range prev {
			_ = windows.AdjustTokenPrivileges(token, false, &prev[i], 0, nil, nil)
		}
		token.Close()
	}
	for _, n := range names {
		p := windows.Tokenprivileges{PrivilegeCount: 1}
		p.Privileges[0].Attributes = windows.SE_PRIVILEGE_ENABLED
		name, _ := windows.UTF16PtrFromString(n)
		if err := windows.LookupPrivilegeValue(nil, name, &p.Privileges[0].Luid); err != nil {
			restore()
			return nil, err
		}
		var old windows.Tokenprivileges
		var size uint32
		if err := windows.AdjustTokenPrivileges(token, false, &p, uint32(unsafe.Sizeof(old)), &old, &size); err != nil {
			restore()
			return nil, err
		}
		prev = append(prev, old) // empty when it was already enabled; a missing privilege surfaces as the caller's NT error
	}
	return restore, nil
}
