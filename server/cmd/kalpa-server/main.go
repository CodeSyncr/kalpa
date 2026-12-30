// kalpa-server: Kalpa's update server, a Nimbus app. Serves the store that
// `kalpa publish` writes, and takes in devices' reports. KALPA_UPDATES names the
// store folder; PORT the port. KALPA_REPORTS names a folder for reports (none
// are taken without it) and KALPA_REPORTS_TOKEN, or the file named by
// KALPA_REPORTS_TOKEN_FILE, what reading them takes. / is the page for people.
// Behind proxies, KALPA_PROXIES lists their networks (10.0.0.0/8,172.16.0.0/12):
// without it, everyone they pass on shares one sender's limit.
package main

import (
	"log"
	"os"
	"strings"

	"github.com/CodeSyncr/nimbus"
	"github.com/CodeSyncr/nimbus/middleware"

	"github.com/CodeSyncr/kalpa/server/reports"
	"github.com/CodeSyncr/kalpa/server/site"
	"github.com/CodeSyncr/kalpa/server/updates"
)

func main() {
	dir := os.Getenv("KALPA_UPDATES")
	if dir == "" {
		log.Fatal("set KALPA_UPDATES to the update store folder")
	}
	app := nimbus.New()
	if p := os.Getenv("KALPA_PROXIES"); p != "" {
		app.Router.Use(middleware.TrustedProxies(strings.Split(p, ",")...))
	}
	app.Register(&updates.Provider{Dir: dir})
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
