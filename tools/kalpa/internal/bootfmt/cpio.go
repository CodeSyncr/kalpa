package bootfmt

import (
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
)

// WriteCpio writes the paths under root (slash-separated, relative) as a
// newc cpio archive, the format the kernel unpacks as an initramfs. Entries
// are sorted, owned by root, and stamped with mtime, so the archive is
// reproducible. Parent directories must be listed before their children;
// sorting guarantees that.
func WriteCpio(w io.Writer, root string, paths []string, mtime int64) error {
	sorted := append([]string{}, paths...)
	sort.Strings(sorted)
	ino := uint32(1)
	pad := func(n int) error {
		if r := n % 4; r != 0 {
			_, err := w.Write(make([]byte, 4-r))
			return err
		}
		return nil
	}
	entry := func(name string, mode uint32, nlink uint32, data []byte) error {
		hdr := fmt.Sprintf("070701%08x%08x%08x%08x%08x%08x%08x%08x%08x%08x%08x%08x%08x",
			ino, mode, 0, 0, nlink, uint32(mtime), len(data), 0, 0, 0, 0, len(name)+1, 0)
		ino++
		if _, err := io.WriteString(w, hdr); err != nil {
			return err
		}
		if _, err := io.WriteString(w, name+"\x00"); err != nil {
			return err
		}
		if err := pad(110 + len(name) + 1); err != nil {
			return err
		}
		if _, err := w.Write(data); err != nil {
			return err
		}
		return pad(len(data))
	}
	for _, rel := range sorted {
		full := filepath.Join(root, filepath.FromSlash(rel))
		fi, err := os.Lstat(full)
		if err != nil {
			return err
		}
		perm := uint32(fi.Mode().Perm())
		if fi.Mode()&fs.ModeSetuid != 0 {
			perm |= 0o4000
		}
		if fi.Mode()&fs.ModeSetgid != 0 {
			perm |= 0o2000
		}
		if fi.Mode()&fs.ModeSticky != 0 {
			perm |= 0o1000
		}
		name := strings.TrimPrefix(rel, "/")
		switch {
		case fi.IsDir():
			err = entry(name, 0o040000|perm, 2, nil)
		case fi.Mode()&fs.ModeSymlink != 0:
			t, err2 := os.Readlink(full)
			if err2 != nil {
				return err2
			}
			err = entry(name, 0o120000|0o777, 1, []byte(t))
		case fi.Mode().IsRegular():
			data, err2 := os.ReadFile(full)
			if err2 != nil {
				return err2
			}
			err = entry(name, 0o100000|perm, 1, data)
		default:
			return fmt.Errorf("%s: unsupported file type in initrd", rel)
		}
		if err != nil {
			return err
		}
	}
	return entry("TRAILER!!!", 0, 1, nil)
}
