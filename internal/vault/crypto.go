// Package vault defines authenticated encryption primitives, not persistent storage.
package vault

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"errors"
	"io"

	"golang.org/x/crypto/argon2"
)

func newAEAD(key []byte) (cipher.AEAD, error) {
	if len(key) != 32 {
		return nil, errors.New("AES-256 requires a 32-byte key")
	}
	block, err := aes.NewCipher(key)
	if err != nil {
		return nil, err
	}
	return cipher.NewGCM(block)
}

func Seal(key, plaintext, context []byte) ([]byte, error) {
	aead, err := newAEAD(key)
	if err != nil {
		return nil, err
	}
	nonce := make([]byte, aead.NonceSize())
	if _, err := io.ReadFull(rand.Reader, nonce); err != nil {
		return nil, err
	}
	return aead.Seal(nonce, nonce, plaintext, context), nil
}

func Open(key, ciphertext, context []byte) ([]byte, error) {
	aead, err := newAEAD(key)
	if err != nil {
		return nil, err
	}
	n := aead.NonceSize()
	if len(ciphertext) < n+aead.Overhead() {
		return nil, errors.New("invalid encrypted record")
	}
	return aead.Open(nil, ciphertext[:n], ciphertext[n:], context)
}

// CheckPassphrase bounds a backup passphrase.
func CheckPassphrase(value []byte) error {
	if len(value) < 14 || len(value) > 1024 {
		return errors.New("backup passphrase must be between 14 and 1024 bytes")
	}
	return nil
}

// PassphraseKey derives a 32-byte backup key with Argon2id.
func PassphraseKey(passphrase, salt []byte) []byte {
	return argon2.IDKey(passphrase, salt, 3, 64*1024, 2, 32)
}
