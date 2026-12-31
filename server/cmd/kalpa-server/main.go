// kalpa-server: Kalpa's update server, a Nimbus app. Serves the store that
// `kalpa publish` writes, and takes in devices' reports. KALPA_UPDATES names the
// store folder; PORT the port. KALPA_REPORTS names a folder for reports (none
// are taken without it) and KALPA_REPORTS_TOKEN, or the file named by
// KALPA_REPORTS_TOKEN_FILE, what reading them takes. / is the page for people, and /code
// the pages and the library of Kalpa Code, from the store's folder code.
// Behind proxies, KALPA_PROXIES lists their networks (10.0.0.0/8,172.16.0.0/12):
// without it, everyone they pass on shares one sender's limit.
//
// `kalpa-server health` asks the one that is running whether it answers.
package main

import (
	"crypto/rand"
	"encoding/hex"
	"log"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/CodeSyncr/nimbus"
	"github.com/CodeSyncr/nimbus/middleware"

	"github.com/CodeSyncr/kalpa/server/code"
	"github.com/CodeSyncr/kalpa/server/reports"
	"github.com/CodeSyncr/kalpa/server/site"
	"github.com/CodeSyncr/kalpa/server/updates"
)

func main() {
	if len(os.Args) == 2 && os.Args[1] == "health" {
		r, err := (&http.Client{Timeout: 5 * time.Second}).Get("http://127.0.0.1:" + os.Getenv("PORT") + "/v1/channels")
		if err != nil {
			log.Fatal(err)
		}
		if r.StatusCode != http.StatusOK {
			log.Fatal(r.Status)
		}
		return
	}
	dir := os.Getenv("KALPA_UPDATES")
	if dir == "" {
		log.Fatal("set KALPA_UPDATES to the update store folder")
	}
	// Nimbus asks for a key to sign with in production. Nothing here is signed, so
	// a new one at every start will do.
	if os.Getenv("APP_KEY") == "" {
		key := make([]byte, 32)
		rand.Read(key)
		os.Setenv("APP_KEY", hex.EncodeToString(key))
	}
	app := nimbus.New()
	if p := os.Getenv("KALPA_PROXIES"); p != "" {
		app.Router.Use(middleware.TrustedProxies(strings.Split(p, ",")...))
	}
	app.Register(&updates.Provider{Dir: dir})
	app.Register(&code.Provider{Dir: filepath.Join(dir, "code")})
	app.Register(&site.Provider{})
	if dir := os.Getenv("KALPA_REPORTS"); dir != "" {
		token := os.Getenv("KALPA_REPORTS_TOKEN")
		if f := os.Getenv("KALPA_REPORTS_TOKEN_FILE"); f != "" {
			b, err := os.ReadFile(f)
			if err != nil {
				log.Fatal(err)
			}
			token = strings.TrimSpace(string(b))
		}
		if len(token) < 32 {
			log.Fatal("set KALPA_REPORTS_TOKEN to at least 32 characters (openssl rand -hex 32)")
		}
		app.Register(&reports.Provider{Store: &reports.Store{Dir: dir}, Token: token})
	}
	if err := app.Run(); err != nil {
		log.Fatal(err)
	}
}
