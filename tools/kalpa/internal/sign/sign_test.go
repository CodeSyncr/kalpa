package sign

import (
	"errors"
	"os"
	"path/filepath"
	"testing"
)

func TestGenerateSignVerify(t *testing.T) {
	base := filepath.Join(t.TempDir(), "k")
	id, err := Generate(base)
	if err != nil {
		t.Fatal(err)
	}
	if fi, _ := os.Stat(base + ".key"); fi.Mode().Perm() != 0o600 {
		t.Errorf("private key mode %v", fi.Mode().Perm())
	}
	s, err := LoadSigner(base + ".key")
	if err != nil {
		t.Fatal(err)
	}
	v, err := LoadVerifier(base + ".pub")
	if err != nil {
		t.Fatal(err)
	}
	if s.KeyID() != id || v.KeyID() != id {
		t.Fatalf("key ids differ: %s %s %s", id, s.KeyID(), v.KeyID())
	}
	msg := []byte("hello kalpa")
	sig := s.Sign(msg)
	if sig != s.Sign(msg) {
		t.Error("signatures are not deterministic")
	}
	if err := v.Verify(msg, sig); err != nil {
		t.Fatal(err)
	}
	if err := v.Verify([]byte("hello kalpA"), sig); !errors.Is(err, ErrBadSignature) {
		t.Errorf("tampered message verified: %v", err)
	}
	if _, err := Generate(base); err == nil {
		t.Error("Generate overwrote an existing key")
	}
	other := filepath.Join(t.TempDir(), "o")
	Generate(other)
	ov, _ := LoadVerifier(other + ".pub")
	if err := ov.Verify(msg, sig); !errors.Is(err, ErrBadSignature) {
		t.Errorf("wrong key verified: %v", err)
	}
	if _, err := LoadSigner(base + ".pub"); err == nil {
		t.Error("loaded a public key as a signer")
	}
}
