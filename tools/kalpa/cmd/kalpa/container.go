package main

import (
	"errors"
	"flag"
	"fmt"
	"io"
	"path/filepath"
	"strings"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/container"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
)

func cmdContainer(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("container", flag.ContinueOnError)
	update := fs.Bool("update", false, "pin the newest built packages in the lock file first")
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 1 {
		return errors.New("usage: kalpa container [--update] proton/container/kalpa-proton.toml")
	}
	root, err := repoRoot()
	if err != nil {
		return err
	}
	file := pos[0]
	if !filepath.IsAbs(file) {
		file = filepath.Join(root, file)
	}
	d, err := container.Load(file)
	if err != nil {
		return err
	}
	v, err := sign.LoadVerifier(strings.TrimSuffix(keyPath(root), ".key") + ".pub")
	if err != nil {
		return err
	}
	out := filepath.Join(outDir(root), "containers", d.Name)
	r, err := container.Run(container.Options{
		Def: d, Verifier: v, Update: *update, Log: stderr, OutDir: out,
		PkgDir:  filepath.Join(outDir(root), "packages", d.Arch),
		WorkDir: filepath.Join(outDir(root), "work", "container-"+d.Name),
	})
	if err != nil {
		return err
	}
	fmt.Fprintf(stdout, "container %s  version %s  %s  %d packages  %d MB (%d MB unpacked)\n", out, r.Version, r.Digest, r.Packages, r.Size>>20, r.Unpacked>>20)
	return nil
}
