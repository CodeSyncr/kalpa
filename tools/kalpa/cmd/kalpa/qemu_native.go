package main

import (
	"bufio"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"regexp"
	"sort"
	"strings"
	"sync"
	"time"
)

// gpuModes are the screen sizes QEMU's virtual GPU lists in its EDID besides
// the size the Mac window asks for (hw/display/edid-generate.c). The window
// asks for 640x480 before the guest draws anything, so the size the session
// is pinned to must be one of these or the guest falls back to 640x480.
var gpuModes = [][2]int{
	{3840, 2160}, {2560, 1080}, {2048, 1152}, {1920, 1440}, {1920, 1200},
	{1920, 1080}, {1856, 1392}, {1792, 1344}, {1680, 1050}, {1600, 1200},
	{1440, 1050}, {1440, 900}, {1360, 768}, {1280, 1024}, {1280, 960},
	{1280, 768}, {1024, 768},
}

// macTitleBar is the height of a Mac window's title bar, in points.
const macTitleBar = 28

// nativeScreen picks the guest's screen size for --native and whether the
// Mac window runs full screen, scaling the guest to fit. In a window the
// guest is shown 1:1 (one guest pixel per Mac pixel) and the window takes
// the guest's size, so the size has to fit the Mac's screen. A Retina screen
// would show it at half size, so there it runs full screen instead, at
// exactly twice the size.
func nativeScreen(spec string, fullscreen, headless bool, stderr io.Writer) (w, h int, zoom bool, err error) {
	if spec != "auto" {
		if _, err := fmt.Sscanf(spec, "%dx%d", &w, &h); err != nil {
			return 0, 0, false, fmt.Errorf("--screen %q: want WIDTHxHEIGHT or auto", spec)
		}
		for _, m := range gpuModes {
			if m[0] == w && m[1] == h {
				return w, h, fullscreen, nil
			}
		}
		var all []string
		for _, m := range gpuModes {
			all = append(all, fmt.Sprintf("%dx%d", m[0], m[1]))
		}
		return 0, 0, false, fmt.Errorf("--screen %s: the virtual GPU offers %s", spec, strings.Join(all, ", "))
	}
	if headless {
		return 1680, 1050, false, nil
	}
	s, err := macMainScreen()
	if err != nil {
		fmt.Fprintf(stderr, "Screen: could not read this Mac's screen size (%v); using 1440x900\n", err)
		return 1440, 900, fullscreen, nil
	}
	zoom = fullscreen || s.backing >= 1.5
	availW, availH := s.visW, s.visH-macTitleBar
	if zoom {
		availW, availH = s.frameW, s.frameH
	}
	w, h = fitMode(availW, availH)
	how := "in a window, 1:1"
	if zoom {
		how = "full screen"
	}
	fmt.Fprintf(stderr, "Screen: %dx%d %s (this Mac's screen is %.0fx%.0f points at %gx)\n", w, h, how, s.frameW, s.frameH, s.backing)
	return w, h, zoom, nil
}

// fitMode is the largest GPU mode no bigger than w x h (1024x768 if none is).
func fitMode(w, h float64) (int, int) {
	modes := append([][2]int(nil), gpuModes...)
	sort.Slice(modes, func(i, j int) bool { return modes[i][0]*modes[i][1] > modes[j][0]*modes[j][1] })
	for _, m := range modes {
		if float64(m[0]) <= w && float64(m[1]) <= h {
			return m[0], m[1]
		}
	}
	return 1024, 768
}

type macScreen struct {
	frameW, frameH float64 // whole screen, points
	visW, visH     float64 // less the menu bar and the Dock
	backing        float64 // pixels per point
}

// macMainScreen asks AppKit (through osascript) about the screen with the
// menu bar, which is where QEMU opens its window.
func macMainScreen() (macScreen, error) {
	const js = `ObjC.import("AppKit"); var s = $.NSScreen.mainScreen; var f = s.frame, v = s.visibleFrame;` +
		` [f.size.width, f.size.height, v.size.width, v.size.height, s.backingScaleFactor].join(" ")`
	out, err := exec.Command("osascript", "-l", "JavaScript", "-e", js).Output()
	if err != nil {
		return macScreen{}, err
	}
	var s macScreen
	if _, err := fmt.Sscan(string(out), &s.frameW, &s.frameH, &s.visW, &s.visH, &s.backing); err != nil {
		return macScreen{}, fmt.Errorf("osascript said %q", strings.TrimSpace(string(out)))
	}
	return s, nil
}

// watchDisk follows QEMU's events on a QMP socket of its own. The disk is
// set to pause the VM when the Mac can't read or write the disk file (the
// drive it is on went to sleep or away); once the file can be read again,
// it resumes the VM, and the guest's pending reads and writes go through.
func watchDisk(sock, disk string, stderr io.Writer) {
	var c net.Conn
	var err error
	for i := 0; i < 60; i++ {
		if c, err = net.Dial("unix", sock); err == nil {
			break
		}
		time.Sleep(500 * time.Millisecond)
	}
	if err != nil {
		fmt.Fprintf(stderr, "kalpa: not watching the disk: %v\n", err)
		return
	}
	defer c.Close()
	r := bufio.NewReader(c)
	if _, err := r.ReadBytes('\n'); err != nil { // greeting
		return
	}
	var mu sync.Mutex
	send := func(cmd string) {
		mu.Lock()
		defer mu.Unlock()
		fmt.Fprintf(c, `{"execute":%q}`+"\n", cmd)
	}
	send("qmp_capabilities")
	pausedNow := false // only one resume loop runs at a time
	var state sync.Mutex
	for {
		line, err := r.ReadBytes('\n')
		if err != nil {
			return // QEMU is gone
		}
		var ev struct {
			Event string `json:"event"`
			Data  struct {
				Action    string `json:"action"`
				Operation string `json:"operation"`
				Reason    string `json:"reason"`
			} `json:"data"`
		}
		if json.Unmarshal(line, &ev) != nil || ev.Event == "" {
			continue
		}
		switch ev.Event {
		case "BLOCK_IO_ERROR":
			if ev.Data.Action != "stop" {
				continue
			}
			state.Lock()
			already := pausedNow
			pausedNow = true
			state.Unlock()
			if already {
				continue
			}
			fmt.Fprintf(stderr, "\nkalpa: the Mac could not %s the VM's disk file (%s); the VM is paused until it can\n", ev.Data.Operation, ev.Data.Reason)
			go func() {
				for {
					time.Sleep(5 * time.Second)
					state.Lock()
					still := pausedNow
					state.Unlock()
					if !still {
						return
					}
					if diskReadable(disk) {
						send("cont")
					}
				}
			}()
		case "RESUME":
			state.Lock()
			was := pausedNow
			pausedNow = false
			state.Unlock()
			if was {
				fmt.Fprintln(stderr, "kalpa: the disk file answers again; the VM carries on")
			}
		}
	}
}

func diskReadable(p string) bool {
	f, err := os.Open(p)
	if err != nil {
		return false
	}
	defer f.Close()
	buf := make([]byte, 4096)
	_, err = f.ReadAt(buf, 0)
	return err == nil
}

// macTimezone is this Mac's time zone ("Asia/Kolkata"), from /etc/localtime;
// UTC when it can't tell.
func macTimezone() string {
	link, err := os.Readlink("/etc/localtime")
	if err != nil {
		return "UTC"
	}
	_, zone, ok := strings.Cut(link, "zoneinfo/")
	if !ok || !tzName.MatchString(zone) {
		return "UTC"
	}
	return zone
}

var tzName = regexp.MustCompile(`^[A-Za-z0-9_+-]+(/[A-Za-z0-9_+-]+)*$`)

// nativeCreds are the first-boot answers for a windowed VM: the Mac's time
// zone, so the clock matches it, and the defaults the test images use. The
// test images pin /etc/localtime to UTC, which firstboot won't replace, so
// tmpfiles lines also point it at the Mac's zone on every boot.
//
// The VM's clock stops while the Mac sleeps and nothing moves it on after: Kalpa
// builds in no time server (ADR-0007) and QEMU's network names none. So the
// same lines also point time sync at the server the Mac uses, asked every
// minute, and the clock catches up soon after the Mac wakes.
func nativeCreds(zone string) []string {
	lines := []string{
		"L+ /etc/localtime - - - - ../usr/share/zoneinfo/" + zone,
		"d /run/systemd/timesyncd.conf.d 0755 - - -",
		`f+ /run/systemd/timesyncd.conf.d/50-kalpa-qemu.conf 0644 - - - [Time]\nNTP=time.apple.com\nPollIntervalMaxSec=64\n`,
	}
	extra := strings.Join(lines, "\n") + "\n"
	return []string{
		"-smbios", "type=11,value=io.systemd.credential.binary:tmpfiles.extra=" + base64.StdEncoding.EncodeToString([]byte(extra)),
		"-smbios", "type=11,value=io.systemd.credential:firstboot.timezone=" + zone,
		"-smbios", "type=11,value=io.systemd.credential:firstboot.locale=C.UTF-8",
		"-smbios", "type=11,value=io.systemd.credential:firstboot.keymap=us",
	}
}
