// Package sign handles Kalpa's Ed25519 signing keys.
//
// Key files are one header line and one base64 line:
//
//	kalpa-ed25519-private <key-id>
//	<base64 of the 32-byte seed>
//
// The public file uses "kalpa-ed25519-public" and the 32-byte public key.
// The key id is the first 16 hex characters of sha256(public key).
package sign

import (
	"bufio"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"strings"
)

const (
	privHeader = "kalpa-ed25519-private"
	pubHeader  = "kalpa-ed25519-public"
)

// Signer holds a private key.
type Signer struct {
	key ed25519.PrivateKey
}

// Verifier holds a public key.
type Verifier struct {
	key ed25519.PublicKey
}

// KeyID of a public key.
func KeyID(pub ed25519.PublicKey) string {
	sum := sha256.Sum256(pub)
	return hex.EncodeToString(sum[:8])
}

// Generate writes a new key pair to <base>.key (mode 0600) and <base>.pub.
// It refuses to overwrite an existing private key.
func Generate(base string) (keyID string, err error) {
	if _, err := os.Stat(base + ".key"); err == nil {
		return "", fmt.Errorf("%s.key already exists; not overwriting a signing key", base)
	}
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		return "", err
	}
	id := KeyID(pub)
	priv64 := base64.StdEncoding.EncodeToString(priv.Seed())
	pub64 := base64.StdEncoding.EncodeToString(pub)
	if err := os.WriteFile(base+".key", []byte(fmt.Sprintf("%s %s\n%s\n", privHeader, id, priv64)), 0o600); err != nil {
		return "", err
	}
	if err := os.WriteFile(base+".pub", []byte(fmt.Sprintf("%s %s\n%s\n", pubHeader, id, pub64)), 0o644); err != nil {
		return "", err
	}
	return id, nil
}

func readKeyFile(path, header string, size int) ([]byte, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	sc := bufio.NewScanner(f)
	var lines []string
	for sc.Scan() {
		if l := strings.TrimSpace(sc.Text()); l != "" {
			lines = append(lines, l)
		}
	}
	if err := sc.Err(); err != nil {
		return nil, err
	}
	if len(lines) != 2 || !strings.HasPrefix(lines[0], header+" ") {
		return nil, fmt.Errorf("%s: not a %s file", path, header)
	}
	raw, err := base64.StdEncoding.DecodeString(lines[1])
	if err != nil || len(raw) != size {
		return nil, fmt.Errorf("%s: bad key data", path)
	}
	return raw, nil
}

// LoadSigner reads a private key file.
func LoadSigner(path string) (*Signer, error) {
	seed, err := readKeyFile(path, privHeader, ed25519.SeedSize)
	if err != nil {
		return nil, err
	}
	return &Signer{key: ed25519.NewKeyFromSeed(seed)}, nil
}

// LoadVerifier reads a public key file.
func LoadVerifier(path string) (*Verifier, error) {
	pub, err := readKeyFile(path, pubHeader, ed25519.PublicKeySize)
	if err != nil {
		return nil, err
	}
	return &Verifier{key: ed25519.PublicKey(pub)}, nil
}

// NewSigner wraps an in-memory private key (tests).
func NewSigner(k ed25519.PrivateKey) *Signer { return &Signer{key: k} }

// KeyID of the signer's public key.
func (s *Signer) KeyID() string { return KeyID(s.Public().key) }

// Public returns the matching verifier.
func (s *Signer) Public() *Verifier {
	return &Verifier{key: s.key.Public().(ed25519.PublicKey)}
}

// Sig is a detached signature as stored next to signed data.
type Sig struct {
	KeyID string `json:"key_id"`
	Sig   string `json:"sig"` // base64
}

// Sign signs msg. Ed25519 is deterministic, so the same key and message
// always give the same signature (which keeps packages reproducible).
func (s *Signer) Sign(msg []byte) Sig {
	return Sig{KeyID: s.KeyID(), Sig: base64.StdEncoding.EncodeToString(ed25519.Sign(s.key, msg))}
}

// KeyID of the verifier's key.
func (v *Verifier) KeyID() string { return KeyID(v.key) }

// ErrBadSignature means the data or the signature was changed, or a different key signed it.
var ErrBadSignature = errors.New("signature does not verify")

// Verify checks sig over msg.
func (v *Verifier) Verify(msg []byte, sig Sig) error {
	if sig.KeyID != v.KeyID() {
		return fmt.Errorf("%w: signed by key %s, expected %s", ErrBadSignature, sig.KeyID, v.KeyID())
	}
	raw, err := base64.StdEncoding.DecodeString(sig.Sig)
	if err != nil || !ed25519.Verify(v.key, msg, raw) {
		return ErrBadSignature
	}
	return nil
}
