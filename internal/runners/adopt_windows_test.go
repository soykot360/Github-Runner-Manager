package runners

import (
	"bytes"
	"testing"
	"unsafe"

	"golang.org/x/sys/windows"
)

// The runner reads its key with ProtectedData.Unprotect, machine scope, no entropy.
func TestProtectRunnerKeyMatchesTheRunner(t *testing.T) {
	key := []byte(`{"d":"secret"}`)
	sealed, err := protectRunnerKey(key)
	if err != nil {
		t.Fatal(err)
	}
	if bytes.Contains(sealed, key) {
		t.Fatal("the key is stored in plain text")
	}
	in := windows.DataBlob{Size: uint32(len(sealed)), Data: &sealed[0]}
	var out windows.DataBlob
	if err := windows.CryptUnprotectData(&in, nil, nil, 0, nil, windows.CRYPTPROTECT_UI_FORBIDDEN, &out); err != nil {
		t.Fatal(err)
	}
	defer windows.LocalFree(windows.Handle(unsafe.Pointer(out.Data)))
	if got := unsafe.Slice(out.Data, out.Size); !bytes.Equal(got, key) {
		t.Fatalf("decrypted %q", got)
	}
	if _, err := protectRunnerKey(nil); err == nil {
		t.Fatal("an empty key was accepted")
	}
}
