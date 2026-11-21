cp -a "$SRC/." "$DESTDIR/"
# Every user session gets PipeWire with WirePlumber: enabled in /usr, so no preset step is needed.
u="$DESTDIR/usr/lib/systemd/user"
mkdir -p "$u/sockets.target.wants" "$u/pipewire.service.wants"
ln -s ../pipewire.socket "$u/sockets.target.wants/pipewire.socket"
ln -s ../pipewire-pulse.socket "$u/sockets.target.wants/pipewire-pulse.socket"
ln -s ../wireplumber.service "$u/pipewire.service.wants/wireplumber.service"
ln -s wireplumber.service "$u/pipewire-session-manager.service"
# fontconfig reads /etc/fonts/conf.d; the factory /etc carries the link (ADR-0006).
mkdir -p "$DESTDIR/etc/fonts/conf.d"
ln -s /usr/share/fontconfig/conf.avail/60-kalpa-fonts.conf "$DESTDIR/etc/fonts/conf.d/60-kalpa-fonts.conf"
