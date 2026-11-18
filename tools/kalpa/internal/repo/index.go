package repo

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
)

// Index is index.json for one arch directory of packages.
type Index struct {
	Format   int          `json:"format"`
	Arch     string       `json:"arch"`
	Packages []IndexEntry `json:"packages"`
}

// IndexEntry describes one package in the index.
type IndexEntry struct {
	Name          string   `json:"name"`
	Version       string   `json:"version"`
	Release       int      `json:"release"`
	File          string   `json:"file"`
	SHA256        string   `json:"sha256"` // of the whole .kpk
	Size          int64    `json:"size"`
	PayloadSHA256 string   `json:"payload_sha256"`
	InstalledSize int64    `json:"installed_size"`
	Depends       []string `json:"depends"`
	Description   string   `json:"description"`
}

// BuildIndex reads every .kpk in dir, verifies each signature with v, and
// writes index.json plus index.json.sig signed by s. Packages for another
// arch, or with a name/version already seen, are an error.
func BuildIndex(dir, arch string, v *sign.Verifier, s *sign.Signer) (*Index, error) {
	files, err := filepath.Glob(filepath.Join(dir, "*.kpk"))
	if err != nil {
		return nil, err
	}
	sort.Strings(files)
	idx := &Index{Format: Format, Arch: arch, Packages: []IndexEntry{}}
	seen := map[string]string{}
	for _, f := range files {
		pkg, err := Open(f)
		if err != nil {
			return nil, err
		}
		if err := pkg.Verify(v); err != nil {
			return nil, err
		}
		m := pkg.Meta
		if m.Arch != arch {
			return nil, fmt.Errorf("%s: arch %s in the %s repository", f, m.Arch, arch)
		}
		if other, ok := seen[m.Name]; ok {
			return nil, fmt.Errorf("package %s appears twice: %s and %s (prune old builds first)", m.Name, other, filepath.Base(f))
		}
		seen[m.Name] = filepath.Base(f)
		sum, err := FileSHA256(f)
		if err != nil {
			return nil, err
		}
		fi, err := os.Stat(f)
		if err != nil {
			return nil, err
		}
		idx.Packages = append(idx.Packages, IndexEntry{
			Name: m.Name, Version: m.Version, Release: m.Release,
			File: filepath.Base(f), SHA256: sum, Size: fi.Size(),
			PayloadSHA256: m.PayloadSHA256, InstalledSize: m.InstalledSize,
			Depends: m.Depends, Description: m.Description,
		})
	}
	sort.Slice(idx.Packages, func(i, j int) bool { return idx.Packages[i].Name < idx.Packages[j].Name })
	data, err := json.MarshalIndent(idx, "", "  ")
	if err != nil {
		return nil, err
	}
	data = append(data, '\n')
	sig, err := json.Marshal(s.Sign(data))
	if err != nil {
		return nil, err
	}
	if err := os.WriteFile(filepath.Join(dir, "index.json"), data, 0o644); err != nil {
		return nil, err
	}
	if err := os.WriteFile(filepath.Join(dir, "index.json.sig"), append(sig, '\n'), 0o644); err != nil {
		return nil, err
	}
	return idx, nil
}

// LoadIndex reads and verifies dir/index.json.
func LoadIndex(dir string, v *sign.Verifier) (*Index, error) {
	data, err := os.ReadFile(filepath.Join(dir, "index.json"))
	if err != nil {
		return nil, err
	}
	sigData, err := os.ReadFile(filepath.Join(dir, "index.json.sig"))
	if err != nil {
		return nil, err
	}
	var sig sign.Sig
	if err := json.Unmarshal([]byte(strings.TrimSpace(string(sigData))), &sig); err != nil {
		return nil, err
	}
	if err := v.Verify(data, sig); err != nil {
		return nil, fmt.Errorf("index.json: %w", err)
	}
	var idx Index
	return &idx, json.Unmarshal(data, &idx)
}
