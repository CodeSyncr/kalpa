package builder

import (
	"strings"
	"testing"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/recipe"
)

func r(system string, args ...string) *recipe.Recipe {
	rc := &recipe.Recipe{Name: "pkg", Version: "2.0", Release: 1}
	rc.Build.System = system
	rc.Build.ConfigureArgs = args
	if system == "custom" {
		rc.Build.Script = "build.sh"
	}
	return rc
}

func TestEverySystemHasADriver(t *testing.T) {
	for _, sys := range recipe.Systems {
		p, err := For(r(sys), 8)
		if err != nil {
			t.Fatalf("%s: %v", sys, err)
		}
		if len(p.Build) == 0 {
			t.Errorf("%s: no build steps", sys)
		}
		// Only language package managers may use the network, and only to vendor.
		if (sys == "cargo" || sys == "go") != (len(p.Fetch) > 0) {
			t.Errorf("%s: fetch steps = %v", sys, p.Fetch)
		}
		joined := ""
		for _, s := range p.Build {
			joined += strings.Join(s.Args, " ") + " " + strings.Join(s.Env, " ") + "\n"
		}
		if sys != "custom" && !strings.Contains(joined, DestDir) {
			t.Errorf("%s: never installs into %s:\n%s", sys, DestDir, joined)
		}
	}
}

func TestArgsAndPatches(t *testing.T) {
	rc := r("meson", "-Dexamples=disabled", "-Dver=${version}")
	rc.Source.Patches = []string{"a.patch", "b.patch"}
	p, _ := For(rc, 4)
	if p.Build[0].Args[len(p.Build[0].Args)-1] != RecipeDir+"/patches/a.patch" || !strings.HasPrefix(p.Build[1].Name, "patch b") {
		t.Errorf("patches not first, in order: %+v", p.Build[:2])
	}
	cfg := strings.Join(p.Build[2].Args, " ")
	if !strings.Contains(cfg, "-Dexamples=disabled -Dver=2.0") {
		t.Errorf("configure = %s", cfg)
	}
	if !strings.Contains(strings.Join(p.Build[3].Args, " "), "-j 4") {
		t.Errorf("compile = %v", p.Build[3].Args)
	}
}

func TestEnvIsPinned(t *testing.T) {
	env := strings.Join(Env(r("make"), "aarch64", 1700000000, 2), "\n")
	for _, want := range []string{"SOURCE_DATE_EPOCH=1700000000", "KALPA_TARGET=aarch64-kalpa-linux-gnu", "TZ=UTC", "LC_ALL=C.UTF-8"} {
		if !strings.Contains(env, want) {
			t.Errorf("env missing %s", want)
		}
	}
}
