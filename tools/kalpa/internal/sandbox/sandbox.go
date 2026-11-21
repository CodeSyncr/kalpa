// Package sandbox runs build steps in an isolated environment.
//
// The only backend is bubblewrap on Linux: a fresh mount, PID, IPC, UTS and
// user namespace, no network unless the step is a fetch step, an empty
// environment, and only the paths the build needs. On other systems builds
// must run inside a Linux host (docs/adr/0002-build-host.md).
package sandbox

import (
	"context"
	"errors"
	"io"
	"os"
	"os/exec"
	"runtime"
)

// Bind maps a host path into the sandbox.
type Bind struct {
	Src, Dst string
	RW       bool
}

// Spec is one command to run.
type Spec struct {
	// Root is a directory to use as / (an assembled sysroot). When empty the
	// host's /usr is bound read-only instead (stage 0: host tools).
	Root    string
	Binds   []Bind
	Network bool // only for fetch steps
	Dir     string
	Args    []string
	Env     []string
	Stdout  io.Writer
	Stderr  io.Writer
}

// Sandbox runs specs.
type Sandbox interface {
	Name() string
	Run(ctx context.Context, s Spec) error
}

// ErrNeedLinux is returned on hosts that can't sandbox builds.
var ErrNeedLinux = errors.New("builds need a Linux host with bubblewrap (see docs/adr/0002-build-host.md)")

// New returns the sandbox for this host.
func New() (Sandbox, error) {
	if runtime.GOOS != "linux" {
		return nil, ErrNeedLinux
	}
	path, err := exec.LookPath("bwrap")
	if err != nil {
		return nil, errors.New("bwrap not found: install bubblewrap")
	}
	return &Bwrap{Path: path}, nil
}

// Bwrap is the bubblewrap backend.
type Bwrap struct{ Path string }

func (b *Bwrap) Name() string { return "bubblewrap" }

// hostDirs are the top-level host paths offered in host-tools mode. On a
// merged-/usr host most are symlinks into /usr and are recreated as such.
var hostDirs = []string{"/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32"}

// hostEtc are the few /etc files toolchains read.
var hostEtc = []string{"/etc/ld.so.cache", "/etc/ld.so.conf", "/etc/ld.so.conf.d", "/etc/alternatives", "/etc/ssl", "/etc/resolv.conf", "/etc/hosts", "/etc/passwd", "/etc/group"}

// NetEtc are the host files a fetch step needs inside a sysroot.
var NetEtc = []string{"/etc/resolv.conf", "/etc/hosts", "/etc/ssl"}

// HostLink is a top-level host path: either a symlink (Target set) or a real directory.
type HostLink struct {
	Path, Target string
}

func scanHost() []HostLink {
	var out []HostLink
	for _, d := range hostDirs {
		fi, err := os.Lstat(d)
		if err != nil {
			continue
		}
		if fi.Mode()&os.ModeSymlink != 0 {
			t, err := os.Readlink(d)
			if err == nil {
				out = append(out, HostLink{Path: d, Target: t})
			}
			continue
		}
		out = append(out, HostLink{Path: d})
	}
	return out
}

// Args builds the bwrap argv for s. host describes the host's top-level
// directories and is only used when s.Root is empty.
func Args(s Spec, host []HostLink) []string {
	a := []string{
		"--unshare-user", "--unshare-pid", "--unshare-ipc", "--unshare-uts", "--unshare-cgroup-try",
		"--die-with-parent", "--new-session", "--clearenv",
		"--hostname", "kalpa-build",
	}
	if !s.Network {
		a = append(a, "--unshare-net")
	}
	if s.Root != "" {
		a = append(a, "--ro-bind", s.Root, "/")
		// Fetch steps resolve names and check TLS with the host's files; the
		// caller creates their mount points in the root (NetEtc).
		if s.Network {
			for _, e := range NetEtc {
				a = append(a, "--ro-bind-try", e, e)
			}
		}
	} else {
		a = append(a, "--ro-bind", "/usr", "/usr")
		for _, h := range host {
			if h.Target != "" {
				a = append(a, "--symlink", h.Target, h.Path)
			} else {
				a = append(a, "--ro-bind", h.Path, h.Path)
			}
		}
		for _, e := range hostEtc {
			// Name resolution only matters for fetch steps.
			if !s.Network && (e == "/etc/resolv.conf" || e == "/etc/ssl") {
				continue
			}
			a = append(a, "--ro-bind-try", e, e)
		}
	}
	a = append(a, "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp")
	for _, b := range s.Binds {
		flag := "--ro-bind"
		if b.RW {
			flag = "--bind"
		}
		a = append(a, flag, b.Src, b.Dst)
	}
	for _, kv := range s.Env {
		for i := 0; i < len(kv); i++ {
			if kv[i] == '=' {
				a = append(a, "--setenv", kv[:i], kv[i+1:])
				break
			}
		}
	}
	if s.Dir != "" {
		a = append(a, "--chdir", s.Dir)
	}
	a = append(a, "--")
	return append(a, s.Args...)
}

// Run executes s under bwrap.
func (b *Bwrap) Run(ctx context.Context, s Spec) error {
	var host []HostLink
	if s.Root == "" {
		host = scanHost()
	}
	cmd := exec.CommandContext(ctx, b.Path, Args(s, host)...)
	cmd.Env = []string{} // bwrap itself gets nothing either
	cmd.Stdout, cmd.Stderr = s.Stdout, s.Stderr
	return cmd.Run()
}
