cd "$SRC"
v=5.44
sh Configure -des -Dprefix=/usr -Dvendorprefix=/usr \
  -Dprivlib=/usr/lib/perl5/$v/core_perl -Darchlib=/usr/lib/perl5/$v/core_perl \
  -Dsitelib=/usr/lib/perl5/$v/site_perl -Dsitearch=/usr/lib/perl5/$v/site_perl \
  -Dvendorlib=/usr/lib/perl5/$v/vendor_perl -Dvendorarch=/usr/lib/perl5/$v/vendor_perl \
  -Dman1dir=/usr/share/man/man1 -Dman3dir=/usr/share/man/man3 \
  -Duseshrplib -Dusethreads \
  -Dcf_by=kalpa -Dcf_email=root@localhost -Dperladmin=root@localhost -Dmyhostname=kalpa -Dmydomain=.localdomain
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
