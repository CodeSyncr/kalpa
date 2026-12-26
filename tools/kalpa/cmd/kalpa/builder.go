package main

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"

	"golang.org/x/term"
)

// The build container (docs/adr/0002-build-host.md). On a non-Linux machine,
// `kalpa build` and `kalpa shell` run inside it: kalpa cross-compiles itself
// for Linux, mounts the repo at /kalpa, and keeps sources, work trees and
// packages in the Docker volume kalpa-work (a Linux file system, so
// case-sensitive names in upstream trees survive).
const (
	builderVolume = "kalpa-work"
	inBuilderEnv  = "KALPA_IN_BUILDER"
)

func needsBuilder() bool {
	return runtime.GOOS != "linux" && os.Getenv(inBuilderEnv) == ""
}

func docker(args ...string) *exec.Cmd {
	cmd := exec.Command("docker", args...)
	cmd.Stderr = os.Stderr
	return cmd
}

// builderImage builds (once) and returns the image tag for tools/builder.
func builderImage(root string, log io.Writer) (string, error) {
	df, err := os.ReadFile(filepath.Join(root, "tools", "builder", "Dockerfile"))
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256(df)
	tag := "kalpa-builder:" + hex.EncodeToString(sum[:6])
	if docker("image", "inspect", tag).Run() == nil {
		return tag, nil
	}
	fmt.Fprintf(log, "building %s (first run, a few minutes)\n", tag)
	cmd := docker("build", "-t", tag, filepath.Join(root, "tools", "builder"))
	cmd.Stdout = log
	return tag, cmd.Run()
}

// linuxKalpa cross-compiles kalpa for the Docker VM's architecture.
func linuxKalpa(root string) (string, error) {
	out, err := exec.Command("docker", "info", "--format", "{{.Architecture}}").Output()
	if err != nil {
		return "", errors.New("Docker isn't running: start Docker Desktop (docs/adr/0002-build-host.md)")
	}
	goarch := map[string]string{"aarch64": "arm64", "x86_64": "amd64"}[strings.TrimSpace(string(out))]
	if goarch == "" {
		return "", fmt.Errorf("unsupported Docker architecture %q", strings.TrimSpace(string(out)))
	}
	bin := filepath.Join(root, "out", "linux-"+goarch, "kalpa")
	cmd := exec.Command("go", "build", "-trimpath", "-o", bin, "./cmd/kalpa")
	cmd.Dir = filepath.Join(root, "tools", "kalpa")
	cmd.Env = append(os.Environ(), "GOOS=linux", "GOARCH="+goarch, "CGO_ENABLED=0")
	cmd.Stdout, cmd.Stderr = os.Stderr, os.Stderr
	if err := cmd.Run(); err != nil {
		return bin, err
	}
	// The update server too (kalpa gate2 runs it next to QEMU).
	if _, err := os.Stat(filepath.Join(root, "server", "go.mod")); err == nil {
		srv := exec.Command("go", "build", "-trimpath", "-o", filepath.Join(filepath.Dir(bin), "kalpa-server"), "./cmd/kalpa-server")
		srv.Dir = filepath.Join(root, "server")
		srv.Env = cmd.Env
		srv.Stdout, srv.Stderr = os.Stderr, os.Stderr
		if err := srv.Run(); err != nil {
			return bin, err
		}
	}
	return bin, nil
}

// inBuilder runs argv inside the build container and returns its exit error.
func inBuilder(argv []string, stderr io.Writer) error {
	root, err := repoRoot()
	if err != nil {
		return err
	}
	// Docker mounts the real path; the repo may sit behind a symlink.
	if real, err := filepath.EvalSymlinks(root); err == nil {
		root = real
	}
	bin, err := linuxKalpa(root)
	if err != nil {
		return err
	}
	tag, err := builderImage(root, stderr)
	if err != nil {
		return err
	}
	args := []string{"run", "--rm", "--init",
		// bubblewrap needs to create namespaces and mount /proc inside the container.
		"--security-opt", "seccomp=unconfined",
		"--security-opt", "apparmor=unconfined",
		"--security-opt", "systempaths=unconfined",
		"-v", builderVolume + ":/work",
		"-v", root + ":/kalpa",
		"-v", bin + ":/usr/local/bin/kalpa:ro",
		"-v", filepath.Join(filepath.Dir(bin), "kalpa-server") + ":/usr/local/bin/kalpa-server:ro",
		"-e", inBuilderEnv + "=1",
		"-e", "KALPA_ROOT=/kalpa",
		"-e", "KALPA_OUT=/work/out",
		"-e", "KALPA_CACHE=/work/cache",
		"-w", "/kalpa",
	}
	if argv[0] == "qemu" {
		for _, a := range argv[1:] {
			if a == "--vnc" || a == "-vnc" {
				// The VM's screen, reachable from the Mac only.
				args = append(args, "-p", "127.0.0.1:5900:5900")
			}
		}
	}
	if term.IsTerminal(int(os.Stdin.Fd())) && term.IsTerminal(int(os.Stdout.Fd())) {
		args = append(args, "-it")
	}
	// A memory cap for the container, file cache included (Docker's
	// --memory, e.g. "5g"): Docker's Linux VM keeps whatever memory it has
	// touched, so on a Mac with little RAM an uncapped build's file cache
	// pushes macOS into swap.
	if v := os.Getenv("KALPA_BUILDER_MEMORY"); v != "" {
		args = append(args, "--memory", v, "--memory-swap", v)
	}
	for _, kv := range []string{"KALPA_KEY", "SOURCE_DATE_EPOCH"} {
		if v, ok := os.LookupEnv(kv); ok {
			if kv == "KALPA_KEY" {
				rel, err := filepath.Rel(root, v)
				if err != nil || strings.HasPrefix(rel, "..") {
					return errors.New("KALPA_KEY must be inside the repo to reach the build container")
				}
				v = "/kalpa/" + filepath.ToSlash(rel)
			}
			args = append(args, "-e", kv+"="+v)
		}
	}
	args = append(args, tag, "kalpa")
	args = append(args, argv...)
	cmd := exec.Command("docker", args...)
	cmd.Stdin, cmd.Stdout, cmd.Stderr = os.Stdin, os.Stdout, os.Stderr
	return cmd.Run()
}
