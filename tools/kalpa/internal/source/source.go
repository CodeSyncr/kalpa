// Package source downloads recipe sources into a content-addressed cache and
// unpacks them. Nothing leaves the cache without matching its sha256.
package source

import (
	"archive/tar"
	"bufio"
	"bytes"
	"compress/bzip2"
	"compress/gzip"
	"context"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"path"
	"path/filepath"
	"strings"
	"time"

	"github.com/klauspost/compress/zstd"
	"github.com/ulikunitz/xz"
	"github.com/ulikunitz/xz/lzma"
)

// Cache is a directory of sources named by their sha256.
type Cache struct {
	Dir    string
	Client *http.Client
	Log    io.Writer // progress lines; may be nil
}

// ErrHashMismatch means the downloaded bytes are not what the recipe pins.
var ErrHashMismatch = errors.New("sha256 mismatch")

// Path is where a source with this hash lives in the cache.
func (c *Cache) Path(sha string) string { return filepath.Join(c.Dir, sha) }

// Fetch returns the cached file for sha, downloading rawURL if needed.
// A cached file is re-hashed before use, so a corrupted cache is caught.
func (c *Cache) Fetch(ctx context.Context, rawURL, sha string) (string, error) {
	dst := c.Path(sha)
	if got, err := hashFile(dst); err == nil {
		if got == sha {
			return dst, nil
		}
		os.Remove(dst) // corrupt cache entry; fetch again
	}
	if err := os.MkdirAll(c.Dir, 0o755); err != nil {
		return "", err
	}
	u, err := url.Parse(rawURL)
	if err != nil {
		return "", err
	}
	var body io.ReadCloser
	switch u.Scheme {
	case "file":
		body, err = os.Open(u.Path)
		if err != nil {
			return "", err
		}
	case "https":
		if c.Log != nil {
			fmt.Fprintf(c.Log, "fetch %s\n", rawURL)
		}
		client := c.Client
		if client == nil {
			client = &http.Client{Timeout: 30 * time.Minute}
		}
		req, err := http.NewRequestWithContext(ctx, http.MethodGet, rawURL, nil)
		if err != nil {
			return "", err
		}
		req.Header.Set("User-Agent", "kalpa-build/0")
		resp, err := client.Do(req)
		if err != nil {
			return "", err
		}
		if resp.StatusCode != http.StatusOK {
			resp.Body.Close()
			return "", fmt.Errorf("fetch %s: %s", rawURL, resp.Status)
		}
		body = resp.Body
	default:
		return "", fmt.Errorf("unsupported source scheme %q", u.Scheme)
	}
	defer body.Close()

	tmp, err := os.CreateTemp(c.Dir, ".fetch-*")
	if err != nil {
		return "", err
	}
	defer os.Remove(tmp.Name())
	h := sha256.New()
	if _, err := io.Copy(io.MultiWriter(tmp, h), body); err != nil {
		tmp.Close()
		return "", err
	}
	if err := tmp.Close(); err != nil {
		return "", err
	}
	if got := hex.EncodeToString(h.Sum(nil)); got != sha {
		return "", fmt.Errorf("%w for %s: recipe says %s, got %s", ErrHashMismatch, rawURL, sha, got)
	}
	return dst, os.Rename(tmp.Name(), dst)
}

func hashFile(p string) (string, error) {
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

// decompress picks a decoder from the file's magic bytes.
func decompress(r *bufio.Reader) (io.Reader, func(), error) {
	magic, _ := r.Peek(6)
	switch {
	case bytes.HasPrefix(magic, []byte{0x1f, 0x8b}):
		z, err := gzip.NewReader(r)
		return z, func() { z.Close() }, err
	case bytes.HasPrefix(magic, []byte("BZh")):
		return bzip2.NewReader(r), func() {}, nil
	case bytes.HasPrefix(magic, []byte{0xfd, '7', 'z', 'X', 'Z', 0x00}):
		z, err := xz.NewReader(r)
		return z, func() {}, err
	case bytes.HasPrefix(magic, []byte{0x28, 0xb5, 0x2f, 0xfd}):
		z, err := zstd.NewReader(r)
		if err != nil {
			return nil, nil, err
		}
		return z, z.Close, nil
	case bytes.HasPrefix(magic, []byte("LZIP\x01")):
		z, err := lzipReader(r)
		return z, func() {}, err
	default:
		return r, func() {}, nil // assume a plain tar
	}
}

// lzipReader decodes an lzip file's first member (GNU projects such as ed
// ship only .tar.lz). A member is a 6-byte header, an LZMA stream with
// fixed properties (lc=3, lp=0, pb=2) that ends in an end marker, and a
// trailer. The stream is handed to the LZMA decoder behind the classic
// .lzma header it expects: those properties, the dictionary size, and
// "size unknown". The archive's sha256 was checked before this runs.
func lzipReader(r *bufio.Reader) (io.Reader, error) {
	var h [6]byte
	if _, err := io.ReadFull(r, h[:]); err != nil {
		return nil, err
	}
	exp := uint(h[5] & 0x1f)
	if exp < 12 || exp > 29 {
		return nil, fmt.Errorf("lzip: bad dictionary size")
	}
	dict := uint32(1) << exp
	dict -= dict / 16 * uint32(h[5]>>5)
	hdr := make([]byte, 13)
	hdr[0] = 0x5d // (pb*5+lp)*9+lc
	binary.LittleEndian.PutUint32(hdr[1:5], dict)
	binary.LittleEndian.PutUint64(hdr[5:], ^uint64(0))
	return lzma.NewReader(io.MultiReader(bytes.NewReader(hdr), r))
}

// ErrNotArchive means the source is a plain file (a .pem bundle, a single
// script), not a tarball. Callers place it in the tree as-is.
var ErrNotArchive = errors.New("not a tar archive")

// ErrUnsafe is returned for archive entries that would land outside the target.
var ErrUnsafe = errors.New("unsafe archive entry")

// Extract unpacks the tarball at archive into dst. When every entry sits
// under one top-level folder (pipewire-1.2.7/...), that folder is stripped,
// so dst becomes the source tree root.
//
// Modification times are restored from the archive. Build systems compare
// them (configure vs configure.ac, foo.info vs foo.texi); without the real
// times, whether make regenerates a file depends on which second it was
// unpacked in, and the build stops being reproducible.
func Extract(archive, dst string) error {
	top, err := commonTop(archive)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(dst, 0o755); err != nil {
		return err
	}
	type dirTime struct {
		path string
		t    time.Time
	}
	var dirs []dirTime
	err = each(archive, func(h *tar.Header, r io.Reader) error {
		name, ok := clean(h.Name, top)
		if !ok {
			return nil // the stripped top folder itself
		}
		if name == "" {
			return fmt.Errorf("%w: %q", ErrUnsafe, h.Name)
		}
		full := filepath.Join(dst, filepath.FromSlash(name))
		if err := noSymlinkParents(dst, name); err != nil {
			return err
		}
		mode := os.FileMode(h.Mode & 0o777)
		switch h.Typeflag {
		case tar.TypeDir:
			dirs = append(dirs, dirTime{full, h.ModTime})
			return os.MkdirAll(full, mode|0o700)
		case tar.TypeReg, tar.TypeRegA:
			if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
				return err
			}
			os.Remove(full)
			f, err := os.OpenFile(full, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, mode|0o600)
			if err != nil {
				return err
			}
			_, err = io.Copy(f, r)
			if cerr := f.Close(); err == nil {
				err = cerr
			}
			if err != nil {
				return err
			}
			return os.Chtimes(full, h.ModTime, h.ModTime)
		case tar.TypeSymlink:
			if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
				return err
			}
			os.Remove(full)
			return os.Symlink(h.Linkname, full)
		case tar.TypeLink:
			target, ok := clean(h.Linkname, top)
			if !ok || target == "" {
				return fmt.Errorf("%w: hard link %q -> %q", ErrUnsafe, h.Name, h.Linkname)
			}
			if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
				return err
			}
			os.Remove(full)
			return os.Link(filepath.Join(dst, filepath.FromSlash(target)), full)
		case tar.TypeXGlobalHeader, tar.TypeXHeader:
			return nil
		default:
			return nil // fifos, devices: never needed in a source tree
		}
	})
	if err != nil {
		return err
	}
	// Directory times last: creating entries inside a directory changes its time.
	for i := len(dirs) - 1; i >= 0; i-- {
		if err := os.Chtimes(dirs[i].path, dirs[i].t, dirs[i].t); err != nil {
			return err
		}
	}
	return nil
}

// clean normalises an entry name and strips top. ok is false for the top
// folder itself; name is "" for entries that would escape.
func clean(name, top string) (string, bool) {
	n := path.Clean(strings.TrimPrefix(name, "./"))
	if top != "" {
		if n == top {
			return "", false
		}
		n = strings.TrimPrefix(n, top+"/")
	}
	if n == "." {
		return "", false
	}
	if path.IsAbs(n) || n == ".." || strings.HasPrefix(n, "../") {
		return "", true
	}
	return n, true
}

// noSymlinkParents refuses to write through a symlinked directory, which a
// hostile archive could use to escape dst.
func noSymlinkParents(dst, name string) error {
	dir := path.Dir(name)
	cur := dst
	for _, part := range strings.Split(dir, "/") {
		if part == "." || part == "" {
			continue
		}
		cur = filepath.Join(cur, part)
		fi, err := os.Lstat(cur)
		if errors.Is(err, os.ErrNotExist) {
			return nil
		}
		if err != nil {
			return err
		}
		if fi.Mode()&os.ModeSymlink != 0 {
			return fmt.Errorf("%w: %q goes through symlink %q", ErrUnsafe, name, part)
		}
	}
	return nil
}

func commonTop(archive string) (string, error) {
	top := ""
	first := true
	err := each(archive, func(h *tar.Header, _ io.Reader) error {
		if h.Typeflag == tar.TypeXGlobalHeader || h.Typeflag == tar.TypeXHeader {
			return nil
		}
		n := path.Clean(strings.TrimPrefix(h.Name, "./"))
		head, rest, _ := strings.Cut(n, "/")
		isDirOnly := rest == "" && h.Typeflag != tar.TypeDir
		switch {
		case first:
			top, first = head, false
			if isDirOnly {
				top = "" // a plain file at the top level
			}
		case head != top || isDirOnly:
			top = ""
		}
		return nil
	})
	return top, err
}

func each(archive string, fn func(*tar.Header, io.Reader) error) error {
	f, err := os.Open(archive)
	if err != nil {
		return err
	}
	defer f.Close()
	r, closeFn, err := decompress(bufio.NewReaderSize(f, 1<<16))
	if err != nil {
		return err
	}
	defer closeFn()
	tr := tar.NewReader(r)
	for first := true; ; first = false {
		h, err := tr.Next()
		if err == io.EOF {
			return nil
		}
		if err != nil {
			if first && errors.Is(err, tar.ErrHeader) {
				return ErrNotArchive
			}
			return fmt.Errorf("%s: %w", archive, err)
		}
		if err := fn(h, tr); err != nil {
			return err
		}
	}
}
