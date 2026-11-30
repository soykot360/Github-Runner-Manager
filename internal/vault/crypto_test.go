package vault

import (
	"bytes"
	"testing"
)

func TestSealOpen(t *testing.T) {
	key := bytes.Repeat([]byte{7}, 32)
	msg := []byte("example record")
	ctx := []byte("account:example")
	a, err := Seal(key, msg, ctx)
	if err != nil {
		t.Fatal(err)
	}
	b, err := Seal(key, msg, ctx)
	if err != nil || bytes.Equal(a, b) {
		t.Fatal("nonce reuse or seal failure")
	}
	plain, err := Open(key, a, ctx)
	if err != nil || !bytes.Equal(plain, msg) {
		t.Fatal("round trip failed")
	}
	if _, err := Open(key, a, []byte("other")); err == nil {
		t.Fatal("wrong context accepted")
	}
	a[len(a)-1] ^= 1
	if _, err := Open(key, a, ctx); err == nil {
		t.Fatal("tampered record accepted")
	}
	if _, err := Seal([]byte("short"), msg, ctx); err == nil {
		t.Fatal("short key accepted")
	}
	if _, err := Open(key, []byte("short"), ctx); err == nil {
		t.Fatal("truncated record accepted")
	}
}
