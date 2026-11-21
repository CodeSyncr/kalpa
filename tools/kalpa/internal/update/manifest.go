package update

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"

	"github.com/klauspost/compress/zstd"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
)

// Format is the manifest format version kalpad understands.
const Format = 1

// Manifest describes one release of one image (ADR-0010).
type Manifest struct {
	Format   int    `json:"format"`
	Image    string `json:"image"`
	Arch     string `json:"arch"`
	Version  string `json:"version"`
	Channel  string `json:"channel"`
	Created  int64  `json:"created"`
	RootHash string `json:"root_hash"` // dm-verity root hash of usr
	Usr      File   `json:"usr"`
	Verity   File   `json:"verity"`
	// UKIs per target slot ("a", "b"): each boots its own slot (ADR-0011).
	UKIs map[string]File `json:"ukis"`
}

// File is one image file as a list of chunks.
type File struct {
	Name   string  `json:"name,omitempty"`
	Size   int64   `json:"size"`
	SHA256 string  `json:"sha256"`
	Chunks []Chunk `json:"chunks"`
}

// Chunk is one piece of a file, stored compressed under its sha256.
type Chunk struct {
	SHA256 string `json:"sha256"`
	Size   int    `json:"size"`
}

// ChunkPath is where a chunk lives under a store root.
func ChunkPath(store, sha string) string {
	return filepath.Join(store, "chunks", sha[:2], sha+".zst")
}

// Store is a folder served as-is over HTTP:
//
//	chunks/<aa>/<sha256>.zst
//	<channel>/<image>/<arch>/manifest.json(.sig)   latest release
//	releases/<image>/<arch>/<version>/manifest.json(.sig)
type Store struct {
	Dir string
	Log io.Writer
	enc *zstd.Encoder
}

// AddFile chunks the file at path into the store and returns its entry.
// Chunks already present are not written again.
func (s *Store) AddFile(path, name string) (File, int, error) {
	if s.enc == nil {
		enc, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedBestCompression), zstd.WithEncoderConcurrency(1))
		if err != nil {
			return File{}, 0, err
		}
		s.enc = enc
	}
	f, err := os.Open(path)
	if err != nil {
		return File{}, 0, err
	}
	defer f.Close()
	whole := sha256.New()
	out := File{Name: name}
	added := 0
	err = Chunks(io.TeeReader(f, whole), func(c []byte) error {
		sum := sha256.Sum256(c)
		sha := hex.EncodeToString(sum[:])
		out.Chunks = append(out.Chunks, Chunk{SHA256: sha, Size: len(c)})
		out.Size += int64(len(c))
		p := ChunkPath(s.Dir, sha)
		if _, err := os.Stat(p); err == nil {
			return nil
		}
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			return err
		}
		added++
		return writeAtomic(p, s.enc.EncodeAll(c, nil))
	})
	if err != nil {
		return File{}, 0, err
	}
	out.SHA256 = hex.EncodeToString(whole.Sum(nil))
	return out, added, nil
}

// Publish signs m and writes it as the channel's latest release.
func (s *Store) Publish(m *Manifest, signer *sign.Signer) error {
	body, err := json.MarshalIndent(m, "", "  ")
	if err != nil {
		return err
	}
	body = append(body, '\n')
	sig, err := json.Marshal(signer.Sign(body))
	if err != nil {
		return err
	}
	sig = append(sig, '\n')
	for _, dir := range []string{
		filepath.Join(s.Dir, "releases", m.Image, m.Arch, m.Version),
		filepath.Join(s.Dir, m.Channel, m.Image, m.Arch), // last: the release appears once it is complete
	} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			return err
		}
		// The signature first, so a reader never sees a new manifest with an old signature.
		if err := writeAtomic(filepath.Join(dir, "manifest.json.sig"), sig); err != nil {
			return err
		}
		if err := writeAtomic(filepath.Join(dir, "manifest.json"), body); err != nil {
			return err
		}
	}
	return nil
}

// ErrTampered means a manifest or chunk failed its signature or hash check.
var ErrTampered = errors.New("update data failed verification")

// VerifyManifest checks body against its detached signature and decodes it.
func VerifyManifest(body, sigJSON []byte, v *sign.Verifier) (*Manifest, error) {
	var sig sign.Sig
	if err := json.Unmarshal(sigJSON, &sig); err != nil {
		return nil, fmt.Errorf("%w: unreadable signature", ErrTampered)
	}
	if err := v.Verify(body, sig); err != nil {
		return nil, fmt.Errorf("%w: %v", ErrTampered, err)
	}
	var m Manifest
	dec := json.NewDecoder(bytes.NewReader(body))
	dec.DisallowUnknownFields()
	if err := dec.Decode(&m); err != nil {
		return nil, err
	}
	if m.Format != Format {
		return nil, fmt.Errorf("manifest format %d; this tool reads %d", m.Format, Format)
	}
	return &m, nil
}

func writeAtomic(path string, b []byte) error {
	tmp := path + ".tmp"
	if err := os.WriteFile(tmp, b, 0o644); err != nil {
		return err
	}
	return os.Rename(tmp, path)
}
