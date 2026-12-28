// Package container makes an OCI image from Kalpa packages that a lock file
// pins by hash. The same lock gives the same image, byte for byte
// (docs/kalpa-proton.md, section 4).
package container

import (
	"archive/tar"
	"bytes"
	"crypto/sha256"
	"debug/elf"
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

	"github.com/BurntSushi/toml"
	"github.com/klauspost/compress/zstd"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/repo"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
)

// Def says what is in a container.
type Def struct {
	Name        string            `toml:"name"`
	Version     string            `toml:"version"`
	Arch        string            `toml:"arch"`
	Description string            `toml:"description"`
	Packages    []string          `toml:"packages"` // what they need comes too
	Drop        []string          `toml:"drop"`     // path patterns; each must match something
	Links       map[string]string `toml:"links"`
	Files       map[string]string `toml:"files"` // contents
	ListAt      string            `toml:"list_at"`

	File string `toml:"-"`
}

// Pin is one package of a lock file.
type Pin struct {
	Name    string `json:"name"`
	Version string `json:"version"`
	Release int    `json:"release"`
	SHA256  string `json:"payload_sha256"`
}

func (p Pin) String() string { return fmt.Sprintf("%s-%s-%d", p.Name, p.Version, p.Release) }

// Lock pins the packages, and the date files get.
type Lock struct {
	Epoch    int64 `json:"source_date_epoch"`
	Packages []Pin `json:"packages"`
}

// Load reads and checks a definition.
func Load(file string) (*Def, error) {
	var d Def
	md, err := toml.DecodeFile(file, &d)
	if err != nil {
		return nil, err
	}
	d.File = file
	var p []string
	for _, k := range md.Undecoded() {
		p = append(p, fmt.Sprintf("unknown key %q", k.String()))
	}
	if d.Name == "" || d.Version == "" || len(d.Packages) == 0 {
		p = append(p, "name, version and packages are required")
	}
	if goArch[d.Arch] == "" {
		p = append(p, fmt.Sprintf("arch %q is not x86_64 or aarch64", d.Arch))
	}
	paths := append([]string{}, d.Drop...)
	for k := range d.Links {
		paths = append(paths, k)
	}
	for k := range d.Files {
		paths = append(paths, k)
	}
	if d.ListAt != "" {
		paths = append(paths, d.ListAt)
	}
	for _, x := range paths {
		if x == "" || x == "." || path.IsAbs(x) || path.Clean(x) != x || strings.HasPrefix(x, "..") {
			p = append(p, fmt.Sprintf("path %q must be relative to the container's root", x))
		}
	}
	if len(p) > 0 {
		return nil, fmt.Errorf("%s:\n  - %s", file, strings.Join(p, "\n  - "))
	}
	return &d, nil
}

var goArch = map[string]string{"x86_64": "amd64", "aarch64": "arm64"}

// LockFile is where a definition's lock is: beside it.
func (d *Def) LockFile() string { return strings.TrimSuffix(d.File, ".toml") + ".lock.json" }

// Options say where things are.
type Options struct {
	Def      *Def
	PkgDir   string
	WorkDir  string // emptied first
	OutDir   string // the OCI layout
	Verifier *sign.Verifier
	Update   bool // pin today's newest packages
	Log      io.Writer
}

// Result describes the image that was written.
type Result struct {
	Digest   string // the manifest's: the image's identity
	Version  string // the definition's version and what is really inside
	Size     int64  // of the layer
	Packages int
	Unpacked int64
}

func (o *Options) logf(f string, a ...any) { fmt.Fprintf(o.Log, "==> "+f+"\n", a...) }

// Run makes the image.
func Run(o Options) (*Result, error) {
	d := o.Def
	if o.Update {
		if err := o.pin(); err != nil {
			return nil, err
		}
	}
	lock, raw, err := d.readLock()
	if err != nil {
		return nil, err
	}
	stage := filepath.Join(o.WorkDir, "rootfs")
	if err := os.RemoveAll(o.WorkDir); err != nil {
		return nil, err
	}
	if err := os.MkdirAll(stage, 0o755); err != nil {
		return nil, err
	}
	o.logf("%s %s: %d packages", d.Name, d.Version, len(lock.Packages))
	if err := o.unpack(lock, stage); err != nil {
		return nil, err
	}
	if err := d.finish(stage, raw); err != nil {
		return nil, err
	}
	if err := checkLibraries(stage); err != nil {
		return nil, err
	}
	o.logf("writing the image")
	res, err := o.write(stage, lock.Epoch)
	if err != nil {
		return nil, err
	}
	res.Packages = len(lock.Packages)
	return res, os.RemoveAll(o.WorkDir)
}

// closure lists what the wanted packages need, themselves included.
func closure(want []string, have map[string]*repo.Meta) ([]*repo.Meta, error) {
	seen := map[string]bool{}
	var out []*repo.Meta
	var visit func(pkg, from string) error
	visit = func(pkg, from string) error {
		if seen[pkg] {
			return nil
		}
		m, ok := have[pkg]
		if !ok {
			return fmt.Errorf("%s needs the package %q", from, pkg)
		}
		seen[pkg] = true
		out = append(out, m)
		for _, x := range m.Depends {
			if err := visit(x, pkg); err != nil {
				return err
			}
		}
		return nil
	}
	for _, w := range want {
		if err := visit(w, "the container"); err != nil {
			return nil, err
		}
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name < out[j].Name })
	return out, nil
}

// pin writes a lock file with the newest built packages.
func (o *Options) pin() error {
	files, err := filepath.Glob(filepath.Join(o.PkgDir, "*.kpk"))
	if err != nil {
		return err
	}
	have := map[string]*repo.Meta{}
	for _, f := range files {
		m, err := repo.ReadMeta(f)
		if err != nil {
			return err
		}
		if cur, ok := have[m.Name]; !ok || m.Newer(cur) {
			have[m.Name] = m
		}
	}
	ms, err := closure(o.Def.Packages, have)
	if err != nil {
		return fmt.Errorf("%w, which isn't built for %s", err, o.Def.Arch)
	}
	var l Lock
	for _, m := range ms {
		l.Epoch = max(l.Epoch, m.SourceDateEpoch)
		l.Packages = append(l.Packages, Pin{m.Name, m.Version, m.Release, m.PayloadSHA256})
	}
	b, err := json.MarshalIndent(l, "", "  ")
	if err != nil {
		return err
	}
	return os.WriteFile(o.Def.LockFile(), append(b, '\n'), 0o644)
}

func (d *Def) readLock() (*Lock, []byte, error) {
	b, err := os.ReadFile(d.LockFile())
	if errors.Is(err, fs.ErrNotExist) {
		return nil, nil, fmt.Errorf("%s doesn't exist: run again with --update to pin the packages", d.LockFile())
	}
	if err != nil {
		return nil, nil, err
	}
	var l Lock
	if err := json.Unmarshal(b, &l); err != nil {
		return nil, nil, fmt.Errorf("%s: %w", d.LockFile(), err)
	}
	return &l, b, nil
}

// unpack puts the pinned packages, and no others, into stage. Two packages
// may share folders and equal links, never files.
func (o *Options) unpack(l *Lock, stage string) error {
	type entry struct {
		pkg  string
		kind byte
		link string
	}
	seen := map[string]entry{}
	metas := map[string]*repo.Meta{}
	for _, pin := range l.Packages {
		m := repo.Meta{Name: pin.Name, Version: pin.Version, Release: pin.Release, Arch: o.Def.Arch}
		p, err := repo.Open(filepath.Join(o.PkgDir, m.FileName()))
		if err != nil {
			return fmt.Errorf("the lock file pins %s: %w", pin, err)
		}
		if err := p.Verify(o.Verifier); err != nil {
			return err
		}
		if p.Meta.PayloadSHA256 != pin.SHA256 {
			return fmt.Errorf("%s isn't the one the lock file pins; if it was rebuilt on purpose, run again with --update", pin)
		}
		hdrs, err := p.Headers()
		if err != nil {
			return err
		}
		for _, h := range hdrs {
			name, cur := strings.TrimSuffix(h.Name, "/"), entry{pin.Name, h.Typeflag, h.Linkname}
			if was, ok := seen[name]; ok {
				if was.kind != cur.kind || cur.kind == tar.TypeReg || was.link != cur.link {
					return fmt.Errorf("%s is in both %s and %s", name, was.pkg, cur.pkg)
				}
				continue
			}
			seen[name] = cur
		}
		if err := p.Extract(stage); err != nil {
			return err
		}
		metas[pin.Name] = &p.Meta
	}
	// The definition may have changed since the lock was made.
	need, err := closure(o.Def.Packages, metas)
	if err != nil {
		return fmt.Errorf("%w, which the lock file doesn't have; run again with --update", err)
	}
	if len(need) != len(l.Packages) {
		return errors.New("the lock file has packages nothing needs any more; run again with --update")
	}
	return nil
}

// finish drops what games don't need and adds the definition's own files.
func (d *Def) finish(stage string, lock []byte) error {
	for _, pat := range d.Drop {
		hits, err := filepath.Glob(filepath.Join(stage, filepath.FromSlash(pat)))
		if err != nil {
			return fmt.Errorf("drop %q: %w", pat, err)
		}
		if len(hits) == 0 {
			return fmt.Errorf("drop %q matches nothing: remove it from %s", pat, d.File)
		}
		for _, h := range hits {
			if err := os.RemoveAll(h); err != nil {
				return err
			}
		}
	}
	files := map[string]string{}
	for k, v := range d.Files {
		files[k] = v
	}
	if d.ListAt != "" {
		files[d.ListAt] = string(lock)
	}
	for name, body := range files {
		at := filepath.Join(stage, filepath.FromSlash(name))
		if err := os.MkdirAll(filepath.Dir(at), 0o755); err != nil {
			return err
		}
		// Not through a link that a package left there.
		if err := os.RemoveAll(at); err != nil {
			return err
		}
		if err := os.WriteFile(at, []byte(body), 0o644); err != nil {
			return err
		}
	}
	for name, to := range d.Links {
		at := filepath.Join(stage, filepath.FromSlash(name))
		if was, err := os.Readlink(at); err == nil && was == to {
			continue
		}
		if err := os.Symlink(to, at); err != nil {
			return err
		}
	}
	// Nothing in here runs as another user.
	return filepath.WalkDir(stage, func(p string, e fs.DirEntry, err error) error {
		if err != nil || e.Type()&fs.ModeSymlink != 0 {
			return err
		}
		fi, err := e.Info()
		if err != nil {
			return err
		}
		if fi.Mode()&(fs.ModeSetuid|fs.ModeSetgid|fs.ModeSticky) != 0 {
			return os.Chmod(p, fi.Mode().Perm())
		}
		return nil
	})
}

// checkLibraries makes sure that every program and library finds the
// libraries it names inside the container.
func checkLibraries(stage string) error {
	var absent []string
	err := filepath.WalkDir(stage, func(p string, e fs.DirEntry, err error) error {
		if err != nil || !e.Type().IsRegular() {
			return err
		}
		f, err := elf.Open(p)
		if err != nil {
			return nil // not a Linux program
		}
		defer f.Close()
		if f.Type != elf.ET_EXEC && f.Type != elf.ET_DYN {
			return nil
		}
		needs, err := f.ImportedLibraries()
		if err != nil {
			return nil // nothing to load at run time
		}
		// Beside it too: Wine opens its own modules, which name each other.
		dirs := []string{filepath.Join(stage, "usr/lib"), filepath.Dir(p)}
		for _, tag := range []elf.DynTag{elf.DT_RUNPATH, elf.DT_RPATH} {
			vals, _ := f.DynString(tag)
			for _, v := range vals {
				for _, dir := range strings.Split(v, ":") {
					if strings.HasPrefix(dir, "$ORIGIN") {
						dirs = append(dirs, filepath.Join(filepath.Dir(p), strings.TrimPrefix(dir, "$ORIGIN")))
					} else {
						dirs = append(dirs, filepath.Join(stage, dir))
					}
				}
			}
		}
	next:
		for _, n := range needs {
			for _, dir := range dirs {
				if _, err := os.Stat(filepath.Join(dir, n)); err == nil {
					continue next
				}
			}
			rel, _ := filepath.Rel(stage, p)
			absent = append(absent, fmt.Sprintf("%s needs %s", rel, n))
		}
		return nil
	})
	if err == nil && len(absent) > 0 {
		err = fmt.Errorf("libraries that aren't in the container:\n  - %s", strings.Join(absent, "\n  - "))
	}
	return err
}

// Install unpacks the image in the OCI layout dir into dst: its files in
// dst/rootfs, and its version in dst/version. Every blob is checked against
// the digest that names it.
func Install(dir, dst string) error {
	blob := func(digest string) ([]byte, error) {
		name, ok := strings.CutPrefix(digest, "sha256:")
		if b, err := hex.DecodeString(name); !ok || err != nil || len(b) != sha256.Size {
			return nil, fmt.Errorf("%s: bad digest %q", dir, digest)
		}
		b, err := os.ReadFile(filepath.Join(dir, "blobs/sha256", name))
		if err != nil {
			return nil, err
		}
		if sum := sha256.Sum256(b); hex.EncodeToString(sum[:]) != name {
			return nil, fmt.Errorf("%s: %s has been changed", dir, digest)
		}
		return b, nil
	}
	var index struct{ Manifests []descriptor }
	b, err := os.ReadFile(filepath.Join(dir, "index.json"))
	if err != nil {
		return err
	}
	if err := json.Unmarshal(b, &index); err != nil || len(index.Manifests) != 1 {
		return fmt.Errorf("%s: index.json doesn't name one image", dir)
	}
	var man struct {
		Layers      []descriptor
		Annotations map[string]string
	}
	if b, err = blob(index.Manifests[0].Digest); err != nil {
		return err
	}
	if err := json.Unmarshal(b, &man); err != nil || len(man.Layers) != 1 || man.Layers[0].MediaType != mtLayer {
		return fmt.Errorf("%s: not an image kalpa container made", dir)
	}
	version := man.Annotations["org.opencontainers.image.version"]
	if version == "" {
		return fmt.Errorf("%s: the image has no version", dir)
	}
	if b, err = blob(man.Layers[0].Digest); err != nil {
		return err
	}
	z, err := zstd.NewReader(bytes.NewReader(b))
	if err != nil {
		return err
	}
	defer z.Close()
	root := filepath.Join(dst, "rootfs")
	if err := os.MkdirAll(root, 0o755); err != nil {
		return err
	}
	if err := repo.ExtractTar(z, root); err != nil {
		return err
	}
	return os.WriteFile(filepath.Join(dst, "version"), []byte(version+"\n"), 0o644)
}

type descriptor struct {
	MediaType   string            `json:"mediaType"`
	Digest      string            `json:"digest"`
	Size        int64             `json:"size"`
	Platform    *platform         `json:"platform,omitempty"`
	Annotations map[string]string `json:"annotations,omitempty"`
}

type platform struct {
	Architecture string `json:"architecture"`
	OS           string `json:"os"`
}

const (
	mtIndex    = "application/vnd.oci.image.index.v1+json"
	mtManifest = "application/vnd.oci.image.manifest.v1+json"
	mtConfig   = "application/vnd.oci.image.config.v1+json"
	mtLayer    = "application/vnd.oci.image.layer.v1.tar+zstd"
)

// write puts stage into an OCI image layout: one layer, its config, a
// manifest, and the index. The old image stays until the new one is whole.
func (o *Options) write(stage string, epoch int64) (*Result, error) {
	d := o.Def
	paths, err := repo.Collect(stage)
	if err != nil {
		return nil, err
	}
	next := o.OutDir + ".new"
	if err := os.RemoveAll(next); err != nil {
		return nil, err
	}
	blobs := filepath.Join(next, "blobs/sha256")
	if err := os.MkdirAll(blobs, 0o755); err != nil {
		return nil, err
	}

	tmp := filepath.Join(next, "layer")
	f, err := os.Create(tmp)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	packed, plain := sha256.New(), sha256.New()
	// One thread: more can change the bytes from run to run.
	z, err := zstd.NewWriter(io.MultiWriter(f, packed), zstd.WithEncoderLevel(zstd.SpeedBetterCompression), zstd.WithEncoderConcurrency(1), zstd.WithEncoderCRC(true))
	if err != nil {
		return nil, err
	}
	res := &Result{}
	if res.Unpacked, err = repo.WritePayload(io.MultiWriter(z, plain), stage, paths, epoch); err != nil {
		return nil, err
	}
	if err := z.Close(); err != nil {
		return nil, err
	}
	fi, err := f.Stat()
	if err != nil {
		return nil, err
	}
	if err := f.Close(); err != nil {
		return nil, err
	}
	res.Size = fi.Size()
	layer := descriptor{MediaType: mtLayer, Digest: "sha256:" + hex.EncodeToString(packed.Sum(nil)), Size: fi.Size()}
	if err := os.Rename(tmp, filepath.Join(blobs, strings.TrimPrefix(layer.Digest, "sha256:"))); err != nil {
		return nil, err
	}
	diff := hex.EncodeToString(plain.Sum(nil))
	// Two containers with different contents never share a version.
	res.Version = d.Version + "+" + diff[:12]

	blob := func(mt string, v any) (descriptor, error) {
		b, err := json.Marshal(v)
		if err != nil {
			return descriptor{}, err
		}
		sum := sha256.Sum256(b)
		name := hex.EncodeToString(sum[:])
		return descriptor{MediaType: mt, Digest: "sha256:" + name, Size: int64(len(b))}, os.WriteFile(filepath.Join(blobs, name), b, 0o644)
	}
	created := time.Unix(epoch, 0).UTC().Format(time.RFC3339)
	notes := map[string]string{
		"org.opencontainers.image.title":       d.Name,
		"org.opencontainers.image.version":     res.Version,
		"org.opencontainers.image.description": d.Description,
		"org.opencontainers.image.created":     created,
	}
	config, err := blob(mtConfig, map[string]any{
		"created": created, "architecture": goArch[d.Arch], "os": "linux",
		"config":  map[string]any{"Labels": notes},
		"rootfs":  map[string]any{"type": "layers", "diff_ids": []string{"sha256:" + diff}},
		"history": []map[string]any{{"created": created, "created_by": "kalpa container"}},
	})
	if err != nil {
		return nil, err
	}
	manifest, err := blob(mtManifest, map[string]any{
		"schemaVersion": 2, "mediaType": mtManifest, "config": config, "layers": []descriptor{layer}, "annotations": notes,
	})
	if err != nil {
		return nil, err
	}
	res.Digest = manifest.Digest
	manifest.Platform = &platform{goArch[d.Arch], "linux"}
	manifest.Annotations = map[string]string{"org.opencontainers.image.ref.name": d.Version}
	index, err := json.Marshal(map[string]any{"schemaVersion": 2, "mediaType": mtIndex, "manifests": []descriptor{manifest}})
	if err != nil {
		return nil, err
	}
	for name, b := range map[string][]byte{"index.json": index, "oci-layout": []byte(`{"imageLayoutVersion":"1.0.0"}`)} {
		if err := os.WriteFile(filepath.Join(next, name), b, 0o644); err != nil {
			return nil, err
		}
	}
	if err := os.RemoveAll(o.OutDir); err != nil {
		return nil, err
	}
	return res, os.Rename(next, o.OutDir)
}
