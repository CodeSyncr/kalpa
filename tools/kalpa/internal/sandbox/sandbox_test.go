package sandbox

import (
	"strings"
	"testing"
)

func TestNoNetworkByDefault(t *testing.T) {
	a := strings.Join(Args(Spec{Args: []string{"make"}}, nil), " ")
	if !strings.Contains(a, "--unshare-net") {
		t.Errorf("build step has network: %s", a)
	}
	if strings.Contains(a, "/etc/resolv.conf") {
		t.Errorf("build step gets DNS config: %s", a)
	}
	f := strings.Join(Args(Spec{Network: true, Args: []string{"cargo", "fetch"}}, nil), " ")
	if strings.Contains(f, "--unshare-net") || !strings.Contains(f, "/etc/resolv.conf") {
		t.Errorf("fetch step: %s", f)
	}
}

func TestHostAndRootModes(t *testing.T) {
	host := []HostLink{{Path: "/bin", Target: "usr/bin"}, {Path: "/lib64"}}
	a := strings.Join(Args(Spec{Args: []string{"true"}}, host), " ")
	for _, want := range []string{"--ro-bind /usr /usr", "--symlink usr/bin /bin", "--ro-bind /lib64 /lib64", "--clearenv"} {
		if !strings.Contains(a, want) {
			t.Errorf("host mode missing %q: %s", want, a)
		}
	}
	r := strings.Join(Args(Spec{Root: "/w/root", Args: []string{"true"}}, host), " ")
	if !strings.Contains(r, "--ro-bind /w/root /") || strings.Contains(r, "/usr /usr") {
		t.Errorf("root mode: %s", r)
	}
}

func TestBindsEnvDirAndCommand(t *testing.T) {
	s := Spec{
		Binds: []Bind{{Src: "/w/src", Dst: "/build/src", RW: true}, {Src: "/w/recipe", Dst: "/build/recipe"}},
		Env:   []string{"A=1", "CFLAGS=-O2 -pipe", "EQ=a=b"},
		Dir:   "/build/src",
		Args:  []string{"make", "-j8"},
	}
	a := Args(s, nil)
	j := strings.Join(a, " ")
	for _, want := range []string{"--bind /w/src /build/src", "--ro-bind /w/recipe /build/recipe", "--chdir /build/src", "-- make -j8"} {
		if !strings.Contains(j, want) {
			t.Errorf("missing %q: %s", want, j)
		}
	}
	// Values keep their spaces and '=' characters as single argv entries.
	found := 0
	for i := range a {
		if a[i] == "--setenv" && (a[i+2] == "-O2 -pipe" || a[i+2] == "a=b") {
			found++
		}
	}
	if found != 2 {
		t.Errorf("setenv values mangled: %v", a)
	}
	if a[len(a)-3] != "--" {
		t.Errorf("command must follow --: %v", a)
	}
}
