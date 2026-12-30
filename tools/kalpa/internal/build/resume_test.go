package build

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/recipe"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sandbox"
)

// stopped fails every step but the patches, like a build stopped in make.
type stopped struct{ fakeSandbox }

func (s *stopped) Run(ctx context.Context, sp sandbox.Spec) error {
	s.fakeSandbox.Run(ctx, sp)
	if sp.Args[0] != "patch" {
		return errors.New("stopped")
	}
	return nil
}

func patches(sb fakeSandbox) int {
	n := 0
	for _, s := range sb.specs {
		if s.Args[0] == "patch" {
			n++
		}
	}
	return n
}

// The source of a resumed build is already patched, and patch fails on a
// second go.
func TestResumeDoesNotPatchAgain(t *testing.T) {
	src, sha := srcTarball(t)
	root := t.TempDir()
	dir := filepath.Join(root, "core", "hello")
	os.MkdirAll(filepath.Join(dir, "patches"), 0o755)
	body := strings.Replace(helloRecipe("hello", src, sha, ""), "[deps]", "patches = [\"a.patch\", \"b.patch\"]\n[deps]", 1)
	os.WriteFile(filepath.Join(dir, "recipe.toml"), []byte(body), 0o644)
	os.WriteFile(filepath.Join(dir, "patches", "a.patch"), []byte("a\n"), 0o644)
	os.WriteFile(filepath.Join(dir, "patches", "b.patch"), []byte("b\n"), 0o644)
	set, err := recipe.LoadAll(root)
	if err != nil {
		t.Fatal(err)
	}
	cut := &stopped{}
	o := options(t, cut, t.TempDir())
	if _, err := Recipe(context.Background(), set, set.Recipes["hello"], o); err == nil {
		t.Fatal("the stopped build passed")
	}
	if n := patches(cut.fakeSandbox); n != 2 {
		t.Fatalf("%d patches applied at first, want 2", n)
	}
	sb := &fakeSandbox{}
	o.Sandbox, o.Resume, o.KeepWork = sb, true, true
	if _, err := Recipe(context.Background(), set, set.Recipes["hello"], o); err != nil {
		t.Fatal(err)
	}
	if n := patches(*sb); n != 0 {
		t.Errorf("%d patches applied again by a resumed build", n)
	}
	// A clean build has fresh source, so it needs them all.
	sb = &fakeSandbox{}
	o.Sandbox, o.Resume = sb, false
	if _, err := Recipe(context.Background(), set, set.Recipes["hello"], o); err != nil {
		t.Fatal(err)
	}
	if n := patches(*sb); n != 2 {
		t.Errorf("%d patches applied by a clean build, want 2", n)
	}
}
