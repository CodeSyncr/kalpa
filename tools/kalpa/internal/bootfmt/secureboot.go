package bootfmt

import (
	"bytes"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/pem"
	"errors"
	"fmt"
	"math/big"
	"os"
	"path/filepath"
	"time"

	"github.com/foxboron/go-uefi/authenticode"
)

// SecureBootKeys are the three UEFI key pairs Kalpa owns (ADR-0012).
var SecureBootKeys = []string{"PK", "KEK", "db"}

// GenerateSecureBootKeys writes <dir>/{PK,KEK,db}.{key,crt}: RSA-3072
// self-signed certificates valid for 20 years.
func GenerateSecureBootKeys(dir, owner string) error {
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return err
	}
	for _, name := range SecureBootKeys {
		if _, err := os.Stat(filepath.Join(dir, name+".key")); err == nil {
			return fmt.Errorf("%s already exists; refusing to replace Secure Boot keys", filepath.Join(dir, name+".key"))
		}
	}
	for _, name := range SecureBootKeys {
		key, err := rsa.GenerateKey(rand.Reader, 3072)
		if err != nil {
			return err
		}
		serial, _ := rand.Int(rand.Reader, new(big.Int).Lsh(big.NewInt(1), 127))
		now := time.Now().UTC()
		tmpl := &x509.Certificate{
			SerialNumber:          serial,
			Subject:               pkix.Name{CommonName: owner + " " + name, Organization: []string{owner}},
			NotBefore:             now.Add(-time.Hour),
			NotAfter:              now.AddDate(20, 0, 0),
			KeyUsage:              x509.KeyUsageDigitalSignature | x509.KeyUsageCertSign,
			ExtKeyUsage:           []x509.ExtKeyUsage{x509.ExtKeyUsageCodeSigning},
			BasicConstraintsValid: true,
		}
		der, err := x509.CreateCertificate(rand.Reader, tmpl, tmpl, &key.PublicKey, key)
		if err != nil {
			return err
		}
		pk, err := x509.MarshalPKCS8PrivateKey(key)
		if err != nil {
			return err
		}
		if err := os.WriteFile(filepath.Join(dir, name+".key"), pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: pk}), 0o600); err != nil {
			return err
		}
		if err := os.WriteFile(filepath.Join(dir, name+".crt"), pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der}), 0o644); err != nil {
			return err
		}
	}
	return nil
}

// PESigner signs EFI binaries with the db key.
type PESigner struct {
	key  *rsa.PrivateKey
	cert *x509.Certificate
}

// LoadPESigner reads <dir>/db.key and <dir>/db.crt.
func LoadPESigner(dir string) (*PESigner, error) {
	kb, err := os.ReadFile(filepath.Join(dir, "db.key"))
	if err != nil {
		return nil, err
	}
	cb, err := os.ReadFile(filepath.Join(dir, "db.crt"))
	if err != nil {
		return nil, err
	}
	kp, _ := pem.Decode(kb)
	cp, _ := pem.Decode(cb)
	if kp == nil || cp == nil {
		return nil, errors.New("db.key/db.crt are not PEM")
	}
	k, err := x509.ParsePKCS8PrivateKey(kp.Bytes)
	if err != nil {
		return nil, err
	}
	rk, ok := k.(*rsa.PrivateKey)
	if !ok {
		return nil, errors.New("db.key is not an RSA key")
	}
	cert, err := x509.ParseCertificate(cp.Bytes)
	if err != nil {
		return nil, err
	}
	return &PESigner{key: rk, cert: cert}, nil
}

// Sign returns pe with an Authenticode signature appended. The signature
// carries a signing time, so signed files differ between runs in their
// signature only; the signed-over content stays reproducible (ADR-0012).
func (s *PESigner) Sign(pe []byte) ([]byte, error) {
	bin, err := authenticode.Parse(bytes.NewReader(pe))
	if err != nil {
		return nil, fmt.Errorf("parse PE: %w", err)
	}
	if _, err := bin.Sign(s.key, s.cert); err != nil {
		return nil, err
	}
	return bin.Bytes(), nil
}

// Verify checks pe's Authenticode signature against the db certificate.
func (s *PESigner) Verify(pe []byte) error {
	bin, err := authenticode.Parse(bytes.NewReader(pe))
	if err != nil {
		return err
	}
	ok, err := bin.Verify(s.cert)
	if err != nil {
		return err
	}
	if !ok {
		return errors.New("signature does not verify")
	}
	return nil
}

// CertFingerprint is the sha256 of a certificate file's DER, for logs.
func CertFingerprint(path string) string {
	b, err := os.ReadFile(path)
	if err != nil {
		return ""
	}
	p, _ := pem.Decode(b)
	if p == nil {
		return ""
	}
	sum := sha256.Sum256(p.Bytes)
	return fmt.Sprintf("%x", sum[:8])
}
