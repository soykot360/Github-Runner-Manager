//go:build windows

package runners

import (
	"errors"
	"fmt"
	"strings"
	"unsafe"

	"golang.org/x/sys/windows"
)

const (
	sidSystem           = "S-1-5-18"
	sidAdmins           = "S-1-5-32-544"
	sidUsers            = "S-1-5-32-545"
	sidRemoteDesktop    = "S-1-5-32-555"
	sidRemoteManagement = "S-1-5-32-580"
	sidTrustedInstaller = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"

	maskModify = "0x1301bf" // read, write, execute and delete
	maskRead   = "0x1200a9" // read and execute
)

// trustedOwners may own and change the manager's files.
var trustedOwners = map[string]bool{sidSystem: true, sidAdmins: true, sidTrustedInstaller: true}

// fileSD reads a path's owner and DACL.
func fileSD(path string) (*windows.SECURITY_DESCRIPTOR, error) {
	return windows.GetNamedSecurityInfo(path, windows.SE_FILE_OBJECT, windows.OWNER_SECURITY_INFORMATION|windows.GROUP_SECURITY_INFORMATION|windows.DACL_SECURITY_INFORMATION)
}

func ownerSIDOf(path string) (string, error) {
	sd, err := fileSD(path)
	if err != nil {
		return "", err
	}
	owner, _, err := sd.Owner()
	if err != nil {
		return "", err
	}
	return owner.String(), nil
}

// daclParts splits an SDDL string into its DACL flags (P = protected) and ACEs.
func daclParts(sddl string) (flags string, aces []string) {
	i := strings.Index(sddl, "D:")
	if i < 0 {
		return "", nil
	}
	rest := sddl[i+2:]
	j := strings.IndexByte(rest, '(')
	if j < 0 {
		return strings.SplitN(rest, ":", 2)[0], nil
	}
	flags, rest = rest[:j], rest[j:]
	for strings.HasPrefix(rest, "(") {
		end := strings.IndexByte(rest, ')')
		if end < 0 {
			break
		}
		aces = append(aces, rest[:end+1])
		rest = rest[end+1:]
	}
	return flags, aces
}

// aceFields returns an ACE's type, flags and SID.
func aceFields(ace string) (kind, flags, sid string) {
	f := strings.Split(strings.Trim(ace, "()"), ";")
	if len(f) < 6 {
		return "", "", ""
	}
	return f[0], f[1], f[5]
}

func inherited(ace string) bool { _, flags, _ := aceFields(ace); return strings.Contains(flags, "ID") }

// explicitACEs returns a path's own (not inherited) ACEs and whether its DACL is protected.
func explicitACEs(path string) (aces []string, protected bool, err error) {
	sd, err := fileSD(path)
	if err != nil {
		return nil, false, err
	}
	flags, all := daclParts(sd.String())
	for _, a := range all {
		if !inherited(a) {
			aces = append(aces, a)
		}
	}
	return aces, strings.Contains(flags, "P"), nil
}

// setExplicitACEs replaces a path's own ACEs; Windows recomputes inherited
// ones and passes inheritable changes on to children.
func setExplicitACEs(path string, aces []string, protected bool) error {
	var deny, allow []string
	for _, a := range aces {
		if kind, _, _ := aceFields(a); kind == "D" {
			deny = append(deny, a)
		} else {
			allow = append(allow, a)
		}
	}
	flag := ""
	info := windows.SECURITY_INFORMATION(windows.DACL_SECURITY_INFORMATION | windows.UNPROTECTED_DACL_SECURITY_INFORMATION)
	if protected {
		flag = "P"
		info = windows.DACL_SECURITY_INFORMATION | windows.PROTECTED_DACL_SECURITY_INFORMATION
	}
	sd, err := windows.SecurityDescriptorFromString("D:" + flag + strings.Join(append(deny, allow...), ""))
	if err != nil {
		return err
	}
	dacl, _, err := sd.DACL()
	if err != nil {
		return err
	}
	return windows.SetNamedSecurityInfo(path, windows.SE_FILE_OBJECT, info, nil, nil, dacl, nil)
}

// aclFor returns the ACEs path has for sid, and all the others.
func aclFor(aces []string, sid string) (mine, others []string) {
	for _, a := range aces {
		if _, _, s := aceFields(a); strings.EqualFold(s, sid) {
			mine = append(mine, a)
		} else {
			others = append(others, a)
		}
	}
	return mine, others
}

// protectFolder gives a folder a protected DACL: SYSTEM and Administrators
// full control, plus sid with mask when set, inherited by everything below.
func protectFolder(path, sid, mask string) error {
	aces := []string{"(A;OICI;FA;;;SY)", "(A;OICI;FA;;;BA)"}
	if sid != "" {
		aces = append(aces, "(A;OICI;"+mask+";;;"+sid+")")
	}
	return setExplicitACEs(path, aces, true)
}

// createProtected makes a new folder that is private from the start, so no
// one can open it between creation and the DACL change. An existing folder
// must already belong to an administrator.
func createProtected(path string, extra string) error {
	sddl := "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)" + extra
	sd, err := windows.SecurityDescriptorFromString(sddl)
	if err != nil {
		return err
	}
	p, _ := windows.UTF16PtrFromString(path)
	sa := windows.SecurityAttributes{Length: uint32(unsafe.Sizeof(windows.SecurityAttributes{})), SecurityDescriptor: sd}
	err = windows.CreateDirectory(p, &sa)
	if err == nil {
		return nil
	}
	if !errors.Is(err, windows.ERROR_ALREADY_EXISTS) {
		return err
	}
	owner, err := ownerSIDOf(path)
	if err != nil {
		return err
	}
	if !trustedOwners[owner] {
		return fmt.Errorf("%s already exists and belongs to another account; an administrator must delete it first", path)
	}
	return nil
}

const fileDeleteChild = 0x40

const (
	writeFileMask = windows.FILE_WRITE_DATA | windows.FILE_APPEND_DATA | windows.DELETE | windows.WRITE_DAC | windows.WRITE_OWNER | windows.GENERIC_WRITE | windows.GENERIC_ALL
	// In a folder: adding files (a planted DLL in the app's folder) or replacing children.
	writeOwnDirMask = writeFileMask | fileDeleteChild
	// Above it: creating new entries is harmless, replacing existing ones is not.
	writeAncestorMask = fileDeleteChild | windows.DELETE | windows.WRITE_DAC | windows.WRITE_OWNER | windows.GENERIC_ALL
)

// replaceableBy names an account other than SYSTEM, Administrators,
// TrustedInstaller or also that owns path or can change it as mask describes.
func replaceableBy(path string, mask uint32, also string) (string, error) {
	trusted := func(sid string) bool { return trustedOwners[sid] || strings.EqualFold(sid, also) }
	sd, err := fileSD(path)
	if err != nil {
		return "", err
	}
	owner, _, err := sd.Owner()
	if err != nil {
		return "", err
	}
	if !trusted(owner.String()) {
		return owner.String(), nil
	}
	dacl, _, err := sd.DACL()
	if err != nil || dacl == nil {
		return "everyone", err // a NULL DACL grants everyone everything
	}
	for i := uint32(0); i < uint32(dacl.AceCount); i++ {
		var ace *windows.ACCESS_ALLOWED_ACE
		if err := windows.GetAce(dacl, i, &ace); err != nil {
			return "", err
		}
		if ace.Header.AceType != windows.ACCESS_ALLOWED_ACE_TYPE || ace.Header.AceFlags&windows.INHERIT_ONLY_ACE != 0 {
			continue
		}
		sid := (*windows.SID)(unsafe.Pointer(&ace.SidStart)).String()
		if !trusted(sid) && uint32(ace.Mask)&mask != 0 {
			return sid, nil
		}
	}
	return "", nil
}
