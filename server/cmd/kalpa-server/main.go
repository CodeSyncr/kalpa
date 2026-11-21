// kalpa-server: Kalpa's update server, a Nimbus app. Serves the store that
// `kalpa publish` writes. KALPA_UPDATES names the store folder; PORT the port.
package main

import (
	"log"
	"os"

	"github.com/CodeSyncr/nimbus"

	"github.com/CodeSyncr/kalpa/server/updates"
)

func main() {
	dir := os.Getenv("KALPA_UPDATES")
	if dir == "" {
		log.Fatal("set KALPA_UPDATES to the update store folder")
	}
	app := nimbus.New()
	app.Register(&updates.Provider{Dir: dir})
	if err := app.Run(); err != nil {
		log.Fatal(err)
	}
}
