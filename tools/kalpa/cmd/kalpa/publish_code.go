package main

import (
	"archive/zip"
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"sort"
	"strings"
	"time"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
)

// What Kalpa Code reads (ADR-0048). library.json and app.json are signed, and name
// every file by its hash, so the server that hands them out needn't be trusted.
type (
	codeFile struct {
		File   string `json:"file"`
		SHA256 string `json:"sha256"`
		Size   int64  `json:"size"`
	}
	codeExtension struct {
		ID         string   `json:"id"`
		Name       string   `json:"name"`
		About      string   `json:"about"`
		Version    string   `json:"version"`
		License    string   `json:"license"`
		Categories []string `json:"categories"`
		Depends    []string `json:"depends,omitempty"`
		Needs      []string `json:"needs,omitempty"`   // what has to be on the Mac already
		Fetches    []string `json:"fetches,omitempty"` // programs it can download, with their size
		Readme     string   `json:"readme"`
		codeFile
	}
	codeTested struct {
		ID    string `json:"id"`
		Name  string `json:"name"`
		About string `json:"about"`
	}
	codeLibrary struct {
		Format     int             `json:"format"`
		Extensions []codeExtension `json:"extensions"`
		Tested     []codeTested    `json:"tested"` // VS Code extensions from elsewhere that were tried and run
	}
	codeApp struct {
		Format  int                 `json:"format"`
		Version string              `json:"version"`
		Date    string              `json:"date"`
		Notes   []string            `json:"notes"`
		Mac     map[string]codeFile `json:"mac"` // what the app updates itself from, by processor
		Disk    codeFile            `json:"disk"`
		DiskFor string              `json:"disk_for"`
		Others  []codeOther         `json:"others,omitempty"` // installers for Windows and Linux
	}
	codeOther struct {
		OS   string `json:"os"`
		Kind string `json:"kind"`
		Arch string `json:"arch"`
		codeFile
	}
	codeManifest struct {
		Name        string   `json:"name"`
		Publisher   string   `json:"publisher"`
		DisplayName string   `json:"displayName"`
		Description string   `json:"description"`
		Version     string   `json:"version"`
		License     string   `json:"license"`
		Categories  []string `json:"categories"`
		Depends     []string `json:"extensionDependencies"`
		Kalpa       *struct {
			Needs []struct {
				Say string `json:"say"`
				URL string `json:"url"`
			} `json:"needs"`
			Tools []struct {
				Name string `json:"name"`
				MB   int    `json:"mb"`
			} `json:"tools"`
		} `json:"kalpa"`
	}
)

var (
	codeID      = regexp.MustCompile(`^kalpa\.[a-z0-9][a-z0-9-]{0,40}$`)
	codeVersion = regexp.MustCompile(`^\d+\.\d+\.\d+$`)
	codeZip     = regexp.MustCompile(`^Kalpa-Code-(\d+\.\d+\.\d+)-(arm64|x86_64)\.zip$`)
)

// kalpa publish-code: writes the extension library of Kalpa Code, and with --app
// the app itself, into a store folder that server/send-code.sh sends.
func cmdPublishCode(args []string, stdout, stderr io.Writer) error {
	fl := flag.NewFlagSet("publish-code", flag.ContinueOnError)
	key := fl.String("key", "keys/kalpa-code.key", "signing key")
	store := fl.String("store", "", "store folder (default: <out>/code)")
	app := fl.Bool("app", false, "publish the app in code/target/mac too")
	without := fl.String("without", "", "leave out the installers for this system: windows or linux")
	pos, err := parse(fl, args)
	if err != nil {
		return err
	}
	if len(pos) != 0 {
		return errors.New("usage: kalpa publish-code [--app [--without SYSTEM]] [--store DIR]")
	}
	if *without != "" && *without != "windows" && *without != "linux" {
		return fmt.Errorf("--without %s: it takes windows or linux", *without)
	}
	root, err := repoRoot()
	if err != nil {
		return err
	}
	if !filepath.IsAbs(*key) {
		*key = filepath.Join(root, *key)
	}
	signer, err := sign.LoadSigner(*key)
	if err != nil {
		return err
	}
	if *store == "" {
		*store = filepath.Join(outDir(root), "code")
	}
	lib, err := publishLibrary(filepath.Join(root, "code", "library"), *store, signer)
	if err != nil {
		return err
	}
	for _, e := range lib.Extensions {
		fmt.Fprintf(stdout, "%-18s %-8s %4d KB\n", e.ID, e.Version, e.Size>>10+1)
	}
	if *app {
		a, err := publishApp(filepath.Join(root, "code"), *store, *without, signer, time.Now())
		if err != nil {
			return err
		}
		fmt.Fprintf(stdout, "%-18s %-8s %4d MB\n", "Kalpa Code", a.Version, a.Disk.Size>>20)
		for _, o := range a.Others {
			fmt.Fprintf(stdout, "%-18s %-8s %4d MB\n", "  "+o.OS+" "+o.Kind, a.Version, o.Size>>20)
		}
	}
	fmt.Fprintf(stdout, "written to %s\n", *store)
	return nil
}

func publishLibrary(from, store string, signer *sign.Signer) (*codeLibrary, error) {
	dirs, err := filepath.Glob(filepath.Join(from, "*", "package.json"))
	if err != nil {
		return nil, err
	}
	was := &codeLibrary{}
	if err := readSigned(store, "library", signer, was); err != nil {
		return nil, err
	}
	lib := &codeLibrary{Format: 1, Extensions: []codeExtension{}, Tested: []codeTested{}}
	ids := map[string]bool{}
	for _, f := range dirs {
		dir := filepath.Dir(f)
		b, err := os.ReadFile(f)
		if err != nil {
			return nil, err
		}
		var m codeManifest
		if err := json.Unmarshal(b, &m); err != nil {
			return nil, fmt.Errorf("%s: %w", f, err)
		}
		id := m.Publisher + "." + m.Name
		switch {
		case !codeID.MatchString(id) || id != filepath.Base(dir):
			return nil, fmt.Errorf("%s: the folder and the name in package.json must be the same kalpa.<name>", dir)
		case !codeVersion.MatchString(m.Version):
			return nil, fmt.Errorf("%s: a version is three numbers", id)
		case m.Kalpa == nil || m.DisplayName == "" || m.Description == "":
			return nil, fmt.Errorf("%s: needs displayName, description and kalpa", id)
		}
		readme, err := os.ReadFile(filepath.Join(dir, "README.md"))
		if err != nil {
			return nil, err
		}
		pack, err := packExtension(dir)
		if err != nil {
			return nil, err
		}
		e := codeExtension{ID: id, Name: m.DisplayName, About: m.Description, Version: m.Version, License: m.License, Categories: m.Categories, Depends: m.Depends, Readme: string(readme)}
		for _, n := range m.Kalpa.Needs {
			e.Needs = append(e.Needs, n.Say)
		}
		for _, t := range m.Kalpa.Tools {
			e.Fetches = append(e.Fetches, fmt.Sprintf("%s (%d MB)", t.Name, t.MB))
		}
		e.codeFile = describe(id+"-"+m.Version+".zip", pack)
		for _, old := range was.Extensions {
			if old.ID == id && old.SHA256 != e.SHA256 && !newer(e.Version, old.Version) {
				return nil, fmt.Errorf("%s changed: give it a version above %s", id, old.Version)
			}
		}
		if err := putFile(store, e.codeFile, pack); err != nil {
			return nil, err
		}
		ids[id] = true
		lib.Extensions = append(lib.Extensions, e)
	}
	if len(lib.Extensions) == 0 {
		return nil, fmt.Errorf("no extensions in %s", from)
	}
	for _, e := range lib.Extensions {
		for _, d := range e.Depends {
			if !ids[d] {
				return nil, fmt.Errorf("%s needs %s, which isn't in the library", e.ID, d)
			}
		}
	}
	sort.Slice(lib.Extensions, func(i, j int) bool { return lib.Extensions[i].Name < lib.Extensions[j].Name })
	if b, err := os.ReadFile(filepath.Join(from, "tested.json")); err == nil {
		if err := json.Unmarshal(b, &lib.Tested); err != nil {
			return nil, fmt.Errorf("tested.json: %w", err)
		}
	} else if !errors.Is(err, fs.ErrNotExist) {
		return nil, err
	}
	return lib, writeSigned(store, "library", signer, lib)
}

func publishApp(crate, store, without string, signer *sign.Signer, now time.Time) (*codeApp, error) {
	out := filepath.Join(crate, "target", "mac")
	zips, err := filepath.Glob(filepath.Join(out, "Kalpa-Code-*.zip"))
	if err != nil {
		return nil, err
	}
	a := &codeApp{Format: 1, Date: now.UTC().Format(time.DateOnly), Mac: map[string]codeFile{}}
	files := map[string]codeFile{}
	for _, z := range zips {
		m := codeZip.FindStringSubmatch(filepath.Base(z))
		if m == nil || a.Version != "" && a.Version != m[1] {
			return nil, fmt.Errorf("%s: run code/macos/make-dmg.sh again", z)
		}
		a.Version, a.DiskFor = m[1], m[2]
		f, err := describeFile(z)
		if err != nil {
			return nil, err
		}
		a.Mac[m[2]], files[z] = f, f
	}
	if a.Version == "" {
		return nil, fmt.Errorf("no app in %s: run code/macos/make-dmg.sh", out)
	}
	dmg := filepath.Join(out, "Kalpa-Code-"+a.Version+".dmg")
	if a.Disk, err = describeFile(dmg); err != nil {
		return nil, err
	}
	files[dmg] = a.Disk
	if a.Others, err = otherInstallers(crate, a.Version, without, files); err != nil {
		return nil, err
	}
	changes, err := os.ReadFile(filepath.Join(crate, "CHANGES.md"))
	if err != nil {
		return nil, err
	}
	if a.Notes = notesFor(string(changes), a.Version); len(a.Notes) == 0 {
		return nil, fmt.Errorf("code/CHANGES.md says nothing about %s", a.Version)
	}
	was := &codeApp{}
	if err := readSigned(store, "app", signer, was); err != nil {
		return nil, err
	}
	if was.Version != "" && !newer(a.Version, was.Version) && (a.Version != was.Version || a.Disk.SHA256 != was.Disk.SHA256 || !keepsOthers(a.Others, was.Others)) {
		return nil, fmt.Errorf("%s is out already: give this one a higher version", was.Version)
	}
	for from, f := range files {
		b, err := os.ReadFile(from)
		if err != nil {
			return nil, err
		}
		if err := putFile(store, f, b); err != nil {
			return nil, err
		}
	}
	return a, writeSigned(store, "app", signer, a)
}

// keepsOthers reports whether every installer that is out stays as it is. A system can
// join a version later.
func keepsOthers(now, was []codeOther) bool {
	for _, o := range was {
		if !slices.Contains(now, o) {
			return false
		}
	}
	return true
}

// otherInstallers finds what code/pc/make.sh has built, in the order the page lists it. A
// system that wasn't built, or is named in without, is left out, and one of another version is an error.
func otherInstallers(crate, version, without string, files map[string]codeFile) ([]codeOther, error) {
	var v []codeOther
	for _, o := range []struct{ os, kind string }{{"windows", "exe"}, {"linux", "deb"}, {"linux", "tar.gz"}} {
		if o.os == without {
			continue
		}
		dir := filepath.Join(crate, "target", o.os)
		all, err := filepath.Glob(filepath.Join(dir, "Kalpa-Code-*."+o.kind))
		if err != nil {
			return nil, err
		}
		if len(all) == 0 {
			continue
		}
		p := filepath.Join(dir, "Kalpa-Code-"+version+"-x86_64."+o.kind)
		if len(all) > 1 || all[0] != p {
			return nil, fmt.Errorf("%s isn't %s: run code/pc/make.sh again", all[0], version)
		}
		f, err := describeFile(p)
		if err != nil {
			return nil, err
		}
		files[p] = f
		v = append(v, codeOther{o.os, o.kind, "x86_64", f})
	}
	return v, nil
}

// notesFor gives the points under a version's heading.
func notesFor(changes, version string) []string {
	var v []string
	in := false
	for l := range strings.Lines(changes) {
		l = strings.TrimSpace(l)
		if h, ok := strings.CutPrefix(l, "## "); ok {
			in = strings.TrimSpace(h) == version
		} else if p, ok := strings.CutPrefix(l, "- "); ok && in {
			v = append(v, p)
		}
	}
	return v
}

// packExtension zips a folder the way a .vsix is, and always to the same bytes.
func packExtension(dir string) ([]byte, error) {
	var names []string
	err := filepath.WalkDir(dir, func(p string, d fs.DirEntry, err error) error {
		if err != nil || strings.HasPrefix(d.Name(), ".") && p != dir {
			if err == nil && d.IsDir() {
				return fs.SkipDir
			}
			return err
		}
		if d.Type().IsRegular() {
			names = append(names, p)
		}
		return nil
	})
	if err != nil {
		return nil, err
	}
	slices.Sort(names)
	var out bytes.Buffer
	z := zip.NewWriter(&out)
	for _, p := range names {
		rel, err := filepath.Rel(dir, p)
		if err != nil {
			return nil, err
		}
		b, err := os.ReadFile(p)
		if err != nil {
			return nil, err
		}
		w, err := z.CreateHeader(&zip.FileHeader{Name: "extension/" + filepath.ToSlash(rel), Method: zip.Deflate, Modified: time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)})
		if err != nil {
			return nil, err
		}
		if _, err := w.Write(b); err != nil {
			return nil, err
		}
	}
	if err := z.Close(); err != nil {
		return nil, err
	}
	return out.Bytes(), nil
}

func describe(name string, b []byte) codeFile {
	sum := sha256.Sum256(b)
	return codeFile{File: name, SHA256: hex.EncodeToString(sum[:]), Size: int64(len(b))}
}

func describeFile(p string) (codeFile, error) {
	b, err := os.ReadFile(p)
	return describe(filepath.Base(p), b), err
}

func putFile(store string, f codeFile, b []byte) error {
	return writeWhole(filepath.Join(store, "files", f.SHA256, f.File), b)
}

func writeWhole(p string, b []byte) error {
	if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
		return err
	}
	if err := os.WriteFile(p+".part", b, 0o644); err != nil {
		return err
	}
	return os.Rename(p+".part", p)
}

func writeSigned(store, name string, signer *sign.Signer, v any) error {
	b, err := json.MarshalIndent(v, "", " ")
	if err != nil {
		return err
	}
	sig, err := json.Marshal(signer.Sign(b))
	if err != nil {
		return err
	}
	if err := writeWhole(filepath.Join(store, name+".json"), b); err != nil {
		return err
	}
	return writeWhole(filepath.Join(store, name+".json.sig"), sig)
}

// readSigned reads what was published before, or nothing if there was none.
func readSigned(store, name string, signer *sign.Signer, v any) error {
	b, err := os.ReadFile(filepath.Join(store, name+".json"))
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	} else if err != nil {
		return err
	}
	var sig sign.Sig
	s, err := os.ReadFile(filepath.Join(store, name+".json.sig"))
	if err == nil {
		err = json.Unmarshal(s, &sig)
	}
	if err == nil {
		err = signer.Public().Verify(b, sig)
	}
	if err != nil {
		return fmt.Errorf("the %s in %s: %w", name, store, err)
	}
	return json.Unmarshal(b, v)
}

// newer compares versions of three numbers.
func newer(a, b string) bool {
	n := func(v string) (x [3]int) {
		fmt.Sscanf(v, "%d.%d.%d", &x[0], &x[1], &x[2])
		return
	}
	x, y := n(a), n(b)
	return slices.Compare(x[:], y[:]) > 0
}
