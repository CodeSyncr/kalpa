package main

import (
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/update"
)

// kalpa publish IMAGE: chunk a composed image into the update store and make
// it the channel's latest release (docs/adr/0010-update-format.md).
func cmdPublish(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("publish", flag.ContinueOnError)
	channel := fs.String("channel", "dev", "update channel")
	key := fs.String("key", "keys/kalpa-release-dev.key", "release signing key")
	store := fs.String("store", "", "update store folder (default: <out>/updates)")
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 1 {
		return errors.New("usage: kalpa publish [--channel C] [--store DIR] pc|rpi5|aarch64")
	}
	root, err := repoRoot()
	if err != nil {
		return err
	}
	im, _, err := composedImage(root, pos[0])
	if err != nil {
		return err
	}
	signer, err := sign.LoadSigner(filepath.Join(root, *key))
	if err != nil {
		return err
	}
	dir := filepath.Join(outDir(root), "images", im.Name)
	var res struct {
		Version  string `json:"version"`
		RootHash string `json:"root_hash"`
		Epoch    int64  `json:"source_date_epoch"`
	}
	b, err := os.ReadFile(filepath.Join(dir, "manifest.json"))
	if err != nil {
		return fmt.Errorf("%s: compose it first", im.Name)
	}
	if err := json.Unmarshal(b, &res); err != nil || res.Version == "" || res.RootHash == "" {
		return fmt.Errorf("%s was composed before A/B slots; compose it again", im.Name)
	}
	if *store == "" {
		*store = filepath.Join(outDir(root), "updates")
	}
	st := &update.Store{Dir: *store, Log: stderr}
	m := &update.Manifest{
		Format: update.Format, Image: im.Name, Arch: im.Arch, Version: res.Version,
		Channel: *channel, Created: res.Epoch, RootHash: res.RootHash, UKIs: map[string]update.File{},
	}
	parts := filepath.Join(dir, "parts")
	total := 0
	add := func(file, name string) (update.File, error) {
		f, n, err := st.AddFile(filepath.Join(parts, file), name)
		total += n
		if err == nil {
			fmt.Fprintf(stderr, "    %-12s %4d MiB, %5d chunks, %5d new\n", file, f.Size>>20, len(f.Chunks), n)
		}
		return f, err
	}
	if m.Usr, err = add("usr.erofs", ""); err != nil {
		return err
	}
	if m.Verity, err = add("usr.verity", ""); err != nil {
		return err
	}
	for _, slot := range []string{"a", "b"} {
		f, err := add("kalpa-"+slot+".efi", "kalpa-"+slot+".efi")
		if err != nil {
			return fmt.Errorf("%w (the PC and generic ARM images have UKIs; the Pi updates with tryboot)", err)
		}
		m.UKIs[slot] = f
	}
	if err := st.Publish(m, signer); err != nil {
		return err
	}
	fmt.Fprintf(stdout, "published %s %s to %s/%s (%d new chunks)\n", im.Name, m.Version, *store, *channel, total)
	return nil
}
