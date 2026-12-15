// Package builder turns a recipe into the commands that build it. Commands
// use fixed paths inside the sandbox, so they are the same on every host.
package builder

import (
	"fmt"
	"strconv"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/recipe"
)

// Paths inside the sandbox.
const (
	SrcDir    = "/build/src"    // unpacked source tree (writable)
	ObjDir    = "/build/obj"    // out-of-tree build directory
	DestDir   = "/out"          // install root (DESTDIR)
	RecipeDir = "/build/recipe" // the recipe folder, read-only
	HomeDir   = "/build/home"   // HOME, cargo and go caches
	InputsDir = "/build/inputs" // extra repo folders a recipe reads (kalpa.toml build.inputs)
	ExtraDir  = "/build/extra"  // source.extra files, as downloaded
	// Host-tools mode only: in-repo build deps, unpacked.
	SysrootDir = "/sysroot" // the whole deps tree (target headers and libraries)
	ToolsDir   = "/tools"   // its tools/ folder: stage-0 cross tools
	Prefix     = "/usr"
)

// Step is one command.
type Step struct {
	Name string   // short label for logs
	Dir  string   // working directory
	Args []string // argv
	Env  []string // extra KEY=value pairs
}

// Plan is what a build runs. Fetch steps run with network access (to vendor
// language dependencies); Build steps run with the network cut off.
type Plan struct {
	Fetch []Step
	Build []Step
}

// Triple maps a Kalpa arch to its GNU target triple.
func Triple(arch string) string { return arch + "-kalpa-linux-gnu" }

// Env is the base environment of every build step.
func Env(r *recipe.Recipe, arch string, epoch int64, jobs int) []string {
	return []string{
		"PATH=" + ToolsDir + "/bin:/usr/bin:/usr/sbin:/bin:/sbin",
		"HOME=" + HomeDir,
		// The POSIX locale: always present, and the same everywhere.
		"LANG=C",
		"LC_ALL=C",
		"TZ=UTC",
		"SOURCE_DATE_EPOCH=" + strconv.FormatInt(epoch, 10),
		"KALPA_NAME=" + r.Name,
		"KALPA_VERSION=" + r.Version,
		"KALPA_ARCH=" + arch,
		"KALPA_TARGET=" + Triple(arch),
		"KALPA_JOBS=" + strconv.Itoa(jobs),
		"SRC=" + SrcDir,
		"BUILD=" + ObjDir,
		"DESTDIR=" + DestDir,
		"PREFIX=" + Prefix,
		"SYSROOT=" + SysrootDir,
		// Keep build paths out of binaries and debug info.
		"CFLAGS=-O2 -pipe -ffile-prefix-map=/build=.",
		"CXXFLAGS=-O2 -pipe -ffile-prefix-map=/build=.",
		"RUSTFLAGS=--remap-path-prefix=/build=.",
		"CARGO_HOME=" + HomeDir + "/cargo",
		"GOPATH=" + HomeDir + "/go",
		"GOFLAGS=-trimpath -buildvcs=false",
		"GOTOOLCHAIN=local",
	}
}

// For returns the build plan for r.
func For(r *recipe.Recipe, jobs int) (Plan, error) {
	j := strconv.Itoa(jobs)
	args := r.Args()
	var p Plan
	for _, patch := range r.Source.Patches {
		p.Build = append(p.Build, Step{
			Name: "patch " + patch, Dir: SrcDir,
			Args: []string{"patch", "-p1", "-N", "-i", RecipeDir + "/patches/" + patch},
		})
	}
	switch r.Build.System {
	case "meson":
		if len(r.Source.Extra) > 0 {
			// Extra files are wrap sources: meson takes them from the package
			// cache instead of downloading (their .wrap files carry the sha256).
			p.Build = append(p.Build, Step{Name: "wraps", Dir: SrcDir, Args: []string{"sh", "-c",
				"mkdir -p subprojects/packagecache && cp " + ExtraDir + "/* subprojects/packagecache/"}})
		}
		p.Build = append(p.Build,
			Step{Name: "configure", Dir: SrcDir, Args: append([]string{
				"meson", "setup", ObjDir, SrcDir,
				"--prefix=" + Prefix, "--libdir=lib", "--sysconfdir=/etc", "--localstatedir=/var",
				"--buildtype=release", "--wrap-mode=nodownload", "-Db_pie=true",
			}, args...)},
			Step{Name: "compile", Dir: ObjDir, Args: []string{"meson", "compile", "-C", ObjDir, "-j", j}},
			Step{Name: "install", Dir: ObjDir, Args: []string{"meson", "install", "-C", ObjDir, "--no-rebuild", "--destdir", DestDir}},
		)
	case "cmake":
		p.Build = append(p.Build,
			Step{Name: "configure", Dir: SrcDir, Args: append([]string{
				"cmake", "-S", SrcDir, "-B", ObjDir, "-G", "Ninja",
				"-DCMAKE_BUILD_TYPE=Release", "-DCMAKE_INSTALL_PREFIX=" + Prefix,
				"-DCMAKE_INSTALL_LIBDIR=lib", "-DCMAKE_INSTALL_SYSCONFDIR=/etc",
			}, args...)},
			Step{Name: "compile", Dir: ObjDir, Args: []string{"cmake", "--build", ObjDir, "-j", j}},
			Step{Name: "install", Dir: ObjDir, Args: []string{"cmake", "--install", ObjDir}, Env: []string{"DESTDIR=" + DestDir}},
		)
	case "autotools":
		p.Build = append(p.Build,
			// Regenerate configure only when the tarball doesn't ship one.
			Step{Name: "autoreconf", Dir: SrcDir, Args: []string{"sh", "-c", "test -x ./configure || autoreconf -fi"}},
			Step{Name: "configure", Dir: ObjDir, Args: append([]string{
				SrcDir + "/configure",
				"--prefix=" + Prefix, "--libdir=" + Prefix + "/lib",
				"--sysconfdir=/etc", "--localstatedir=/var",
			}, args...)},
			Step{Name: "compile", Dir: ObjDir, Args: []string{"make", "-j" + j}},
			Step{Name: "install", Dir: ObjDir, Args: []string{"make", "DESTDIR=" + DestDir, "install"}},
		)
	case "make":
		p.Build = append(p.Build,
			Step{Name: "compile", Dir: SrcDir, Args: append([]string{"make", "-j" + j, "PREFIX=" + Prefix}, args...)},
			Step{Name: "install", Dir: SrcDir, Args: append([]string{"make", "DESTDIR=" + DestDir, "PREFIX=" + Prefix, "install"}, args...)},
		)
	case "cargo":
		// Only the crates the build's own target needs (not Windows or macOS
		// ones a lock file also lists): builds are native, so that is rustc's host.
		p.Fetch = append(p.Fetch, Step{Name: "vendor", Dir: SrcDir, Args: []string{"sh", "-c",
			`cargo fetch --locked --target "$(rustc -vV | sed -n 's/^host: //p')"`},
			Env: []string{"CARGO_HTTP_CAINFO=/etc/ssl/certs/ca-certificates.crt", "SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt"}})
		p.Build = append(p.Build,
			Step{Name: "install", Dir: SrcDir, Args: append([]string{
				"cargo", "install", "--path", ".", "--root", DestDir + Prefix,
				"--locked", "--offline", "--no-track", "-j", j,
			}, args...)},
		)
	case "go":
		p.Fetch = append(p.Fetch, Step{Name: "vendor", Dir: SrcDir, Args: []string{"go", "mod", "download"}})
		pkgs := args
		if len(pkgs) == 0 {
			pkgs = []string{"."}
		}
		p.Build = append(p.Build,
			Step{Name: "install", Dir: SrcDir, Env: []string{"GOPROXY=off", "CGO_ENABLED=0"},
				Args: append([]string{"go", "build", "-ldflags=-buildid=", "-o", DestDir + Prefix + "/bin/"}, pkgs...)},
		)
	case "custom":
		p.Build = append(p.Build,
			Step{Name: "script", Dir: SrcDir, Args: append([]string{"sh", "-eu", RecipeDir + "/" + r.Build.Script}, args...)},
		)
	default:
		return Plan{}, fmt.Errorf("no driver for build.system %q", r.Build.System)
	}
	return p, nil
}
