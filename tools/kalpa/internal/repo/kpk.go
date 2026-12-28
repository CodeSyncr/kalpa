// Package repo writes and reads Kalpa packages (.kpk) and repository indexes.
//
// A .kpk is an uncompressed tar with exactly three members, in this order:
//
//	meta.json        package metadata, including payload_sha256
//	meta.json.sig    Ed25519 signature over the exact bytes of meta.json
//	payload.tar.zst  the files, as a zstd-compressed tar rooted at /
//
// Every byte is a function of the inputs: entries are sorted, owners are
// root:root, timestamps are SOURCE_DATE_EPOCH, and zstd runs single-threaded.
// See docs/adr/0003-package-format.md.
package repo

import (
	"archive/tar"
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"github.com/klauspost/compress/zstd"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
)

// Format is the .kpk format version written into meta.json.
const Format = 1

// Meta is meta.json.
type Meta struct {
	Format          int      `json:"format"`
	Name            string   `json:"name"`
	Version         string   `json:"version"`
	Release         int      `json:"release"`
	Arch            string   `json:"arch"`
	License         []string `json:"license"`
	Description     string   `json:"description"`
	Depends         []string `json:"depends"`
	Recipe          string   `json:"recipe"`
	RecipeSHA256    string   `json:"recipe_sha256"`
	SourceSHA256    string   `json:"source_sha256"`
	SourceDateEpoch int64    `json:"source_date_epoch"`
	PayloadSHA256   string   `json:"payload_sha256"`
	PayloadSize     int64    `json:"payload_size"`
	InstalledSize   int64    `json:"installed_size"`
	Files           int      `json:"files"`
}

// FileName is the canonical package file name.
func (m *Meta) FileName() string {
	return fmt.Sprintf("%s-%s-%d.%s.kpk", m.Name, m.Version, m.Release, m.Arch)
}

// Collect lists every entry under root as slash-separated relative paths,
// sorted. Directories are included.
func Collect(root string) ([]string, error) {
	var out []string
	err := filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if p == root {
			return nil
		}
		rel, err := filepath.Rel(root, p)
		if err != nil {
			return err
		}
		out = append(out, filepath.ToSlash(rel))
		return nil
	})
	sort.Strings(out)
	return out, err
}

// WithParents adds every parent directory of paths and returns the sorted,
// de-duplicated result.
func WithParents(paths []string) []string {
	set := map[string]bool{}
	for _, p := range paths {
		set[p] = true
		for d := path.Dir(p); d != "." && d != "/"; d = path.Dir(d) {
			set[d] = true
		}
	}
	out := make([]string, 0, len(set))
	for p := range set {
		out = append(out, p)
	}
	sort.Strings(out)
	return out
}

func tarMode(fi fs.FileInfo) int64 {
	m := int64(fi.Mode().Perm())
	if fi.Mode()&fs.ModeSetuid != 0 {
		m |= 0o4000
	}
	if fi.Mode()&fs.ModeSetgid != 0 {
		m |= 0o2000
	}
	if fi.Mode()&fs.ModeSticky != 0 {
		m |= 0o1000
	}
	return m
}

// WritePayload writes the files at paths (relative to root, sorted) as a
// deterministic tar into w and returns the installed size in bytes.
// Only directories, regular files and symlinks are allowed.
func WritePayload(w io.Writer, root string, paths []string, epoch int64) (int64, error) {
	sorted := append([]string{}, paths...)
	sort.Strings(sorted)
	tw := tar.NewWriter(w)
	mtime := time.Unix(epoch, 0).UTC()
	var size int64
	for _, rel := range sorted {
		full := filepath.Join(root, filepath.FromSlash(rel))
		fi, err := os.Lstat(full)
		if err != nil {
			return 0, err
		}
		h := &tar.Header{Name: rel, Mode: tarMode(fi), ModTime: mtime, Uid: 0, Gid: 0}
		switch {
		case fi.IsDir():
			h.Typeflag = tar.TypeDir
			h.Name += "/"
		case fi.Mode()&fs.ModeSymlink != 0:
			h.Typeflag = tar.TypeSymlink
			if h.Linkname, err = os.Readlink(full); err != nil {
				return 0, err
			}
		case fi.Mode().IsRegular():
			h.Typeflag = tar.TypeReg
			h.Size = fi.Size()
			size += fi.Size()
		default:
			return 0, fmt.Errorf("%s: unsupported file type %s (packages hold files, directories and symlinks only)", rel, fi.Mode().Type())
		}
		if err := tw.WriteHeader(h); err != nil {
			return 0, err
		}
		if h.Typeflag == tar.TypeReg {
			f, err := os.Open(full)
			if err != nil {
				return 0, err
			}
			_, err = io.Copy(tw, f)
			f.Close()
			if err != nil {
				return 0, err
			}
		}
	}
	return size, tw.Close()
}

func newZstd(w io.Writer) (*zstd.Encoder, error) {
	return zstd.NewWriter(w,
		zstd.WithEncoderLevel(zstd.SpeedBetterCompression),
		zstd.WithEncoderConcurrency(1), // multi-threaded output can vary
		zstd.WithEncoderCRC(true),
	)
}

// Write builds a .kpk for the files at paths under root and writes it to
// outDir. meta's payload fields are filled in. It returns the file path.
func Write(outDir, root string, paths []string, meta Meta, s *sign.Signer) (string, error) {
	var payload bytes.Buffer
	enc, err := newZstd(&payload)
	if err != nil {
		return "", err
	}
	installed, err := WritePayload(enc, root, paths, meta.SourceDateEpoch)
	if err != nil {
		return "", err
	}
	if err := enc.Close(); err != nil {
		return "", err
	}
	sum := sha256.Sum256(payload.Bytes())
	meta.Format = Format
	meta.PayloadSHA256 = hex.EncodeToString(sum[:])
	meta.PayloadSize = int64(payload.Len())
	meta.InstalledSize = installed
	meta.Files = 0
	for _, p := range paths {
		if fi, err := os.Lstat(filepath.Join(root, filepath.FromSlash(p))); err == nil && !fi.IsDir() {
			meta.Files++
		}
	}
	if meta.Depends == nil {
		meta.Depends = []string{}
	}
	metaJSON, err := json.MarshalIndent(meta, "", "  ")
	if err != nil {
		return "", err
	}
	metaJSON = append(metaJSON, '\n')
	sigJSON, err := json.Marshal(s.Sign(metaJSON))
	if err != nil {
		return "", err
	}
	sigJSON = append(sigJSON, '\n')

	if err := os.MkdirAll(outDir, 0o755); err != nil {
		return "", err
	}
	dst := filepath.Join(outDir, meta.FileName())
	tmp := dst + ".tmp"
	f, err := os.Create(tmp)
	if err != nil {
		return "", err
	}
	tw := tar.NewWriter(f)
	mtime := time.Unix(meta.SourceDateEpoch, 0).UTC()
	for _, m := range []struct {
		name string
		data []byte
	}{{"meta.json", metaJSON}, {"meta.json.sig", sigJSON}, {"payload.tar.zst", payload.Bytes()}} {
		if err := tw.WriteHeader(&tar.Header{Name: m.name, Mode: 0o644, Size: int64(len(m.data)), ModTime: mtime, Typeflag: tar.TypeReg}); err != nil {
			f.Close()
			return "", err
		}
		if _, err := tw.Write(m.data); err != nil {
			f.Close()
			return "", err
		}
	}
	if err := tw.Close(); err != nil {
		f.Close()
		return "", err
	}
	// Data on disk before the rename, or a crash can leave an empty package
	// under its final name, which later builds take as up to date.
	if err := f.Sync(); err != nil {
		f.Close()
		return "", err
	}
	if err := f.Close(); err != nil {
		return "", err
	}
	return dst, os.Rename(tmp, dst)
}

// Package is an opened .kpk.
type Package struct {
	Path     string
	Meta     Meta
	MetaJSON []byte
	Sig      sign.Sig
	payload  []byte
}

// Open reads a .kpk and checks its structure and payload hash. It does not
// check the signature; call Verify for that.
func Open(p string) (*Package, error) {
	f, err := os.Open(p)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	tr := tar.NewReader(f)
	want := []string{"meta.json", "meta.json.sig", "payload.tar.zst"}
	pkg := &Package{Path: p}
	for i := 0; ; i++ {
		h, err := tr.Next()
		if err == io.EOF {
			if i != len(want) {
				return nil, fmt.Errorf("%s: truncated package", p)
			}
			break
		}
		if err != nil {
			return nil, fmt.Errorf("%s: %w", p, err)
		}
		if i >= len(want) || h.Name != want[i] {
			return nil, fmt.Errorf("%s: unexpected member %q", p, h.Name)
		}
		data, err := io.ReadAll(tr)
		if err != nil {
			return nil, err
		}
		switch h.Name {
		case "meta.json":
			pkg.MetaJSON = data
			if err := json.Unmarshal(data, &pkg.Meta); err != nil {
				return nil, fmt.Errorf("%s: meta.json: %w", p, err)
			}
		case "meta.json.sig":
			if err := json.Unmarshal(data, &pkg.Sig); err != nil {
				return nil, fmt.Errorf("%s: meta.json.sig: %w", p, err)
			}
		default:
			pkg.payload = data
		}
	}
	if pkg.Meta.Format != Format {
		return nil, fmt.Errorf("%s: package format %d, this kalpa reads %d", p, pkg.Meta.Format, Format)
	}
	sum := sha256.Sum256(pkg.payload)
	if hex.EncodeToString(sum[:]) != pkg.Meta.PayloadSHA256 {
		return nil, fmt.Errorf("%s: payload does not match payload_sha256", p)
	}
	return pkg, nil
}

// ReadMeta reads only what a .kpk says about itself. Nothing is checked:
// Open and Verify do that before a package is used.
func ReadMeta(p string) (*Meta, error) {
	f, err := os.Open(p)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	tr := tar.NewReader(f)
	h, err := tr.Next()
	if err != nil {
		return nil, fmt.Errorf("%s: %w", p, err)
	}
	if h.Name != "meta.json" {
		return nil, fmt.Errorf("%s: unexpected member %q", p, h.Name)
	}
	var m Meta
	if err := json.NewDecoder(tr).Decode(&m); err != nil {
		return nil, fmt.Errorf("%s: meta.json: %w", p, err)
	}
	return &m, nil
}

// Verify checks the signature on meta.json (which pins the payload hash).
func (p *Package) Verify(v *sign.Verifier) error {
	if err := v.Verify(p.MetaJSON, p.Sig); err != nil {
		return fmt.Errorf("%s: %w", p.Path, err)
	}
	return nil
}

// Headers lists the payload's tar headers (paths, types, link targets).
func (p *Package) Headers() ([]*tar.Header, error) {
	var out []*tar.Header
	err := p.walk(func(h *tar.Header, _ io.Reader) error {
		out = append(out, h)
		return nil
	})
	return out, err
}

// Entries lists the payload's paths.
func (p *Package) Entries() ([]string, error) {
	var out []string
	err := p.walk(func(h *tar.Header, _ io.Reader) error {
		out = append(out, h.Name)
		return nil
	})
	return out, err
}

func (p *Package) walk(fn func(*tar.Header, io.Reader) error) error {
	dec, err := zstd.NewReader(bytes.NewReader(p.payload))
	if err != nil {
		return err
	}
	defer dec.Close()
	return walkTar(dec, fn)
}

func walkTar(r io.Reader, fn func(*tar.Header, io.Reader) error) error {
	tr := tar.NewReader(r)
	for {
		h, err := tr.Next()
		if err == io.EOF {
			return nil
		}
		if err != nil {
			return err
		}
		if err := fn(h, tr); err != nil {
			return err
		}
	}
}

// ErrUnsafePath is returned for payload entries that would escape the target.
var ErrUnsafePath = errors.New("unsafe path in payload")

// Extract unpacks the payload into dst (used to assemble build sysroots and,
// later, images). Ownership is not applied; modes and symlinks are.
func (p *Package) Extract(dst string) error { return p.walk(extractTo(dst)) }

// ExtractTar unpacks a tar the way Extract unpacks a payload.
func ExtractTar(r io.Reader, dst string) error { return walkTar(r, extractTo(dst)) }

func extractTo(dst string) func(*tar.Header, io.Reader) error {
	return func(h *tar.Header, r io.Reader) error {
		name := path.Clean(strings.TrimSuffix(h.Name, "/"))
		if path.IsAbs(name) || name == ".." || strings.HasPrefix(name, "../") {
			return fmt.Errorf("%w: %q", ErrUnsafePath, h.Name)
		}
		full := filepath.Join(dst, filepath.FromSlash(name))
		mode := fs.FileMode(h.Mode & 0o777)
		switch h.Typeflag {
		case tar.TypeDir:
			return os.MkdirAll(full, mode|0o700)
		case tar.TypeSymlink:
			if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
				return err
			}
			os.Remove(full)
			return os.Symlink(h.Linkname, full)
		case tar.TypeReg:
			if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
				return err
			}
			f, err := os.OpenFile(full, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, mode)
			if err != nil {
				return err
			}
			if _, err := io.Copy(f, r); err != nil {
				f.Close()
				return err
			}
			if err := f.Close(); err != nil {
				return err
			}
			if h.Mode&0o7000 != 0 {
				return os.Chmod(full, fileModeWithSpecial(h.Mode))
			}
			return nil
		default:
			return fmt.Errorf("%s: unsupported entry type %q", h.Name, h.Typeflag)
		}
	}
}

func fileModeWithSpecial(m int64) fs.FileMode {
	mode := fs.FileMode(m & 0o777)
	if m&0o4000 != 0 {
		mode |= fs.ModeSetuid
	}
	if m&0o2000 != 0 {
		mode |= fs.ModeSetgid
	}
	if m&0o1000 != 0 {
		mode |= fs.ModeSticky
	}
	return mode
}

// FileSHA256 hashes a whole file.
func FileSHA256(p string) (string, error) {
	f, err := os.Open(p)
	if err != nil {
		return "", err
	}
	defer f.Close()
	h := sha256.New()
	if _, err := io.Copy(h, f); err != nil {
		return "", err
	}
	return hex.EncodeToString(h.Sum(nil)), nil
}
