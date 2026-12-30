# kalpa-server in a container: one program and nothing else. deploy.sh builds the
# program first and sends it along with this file.
FROM scratch
COPY kalpa-server /kalpa-server
USER 65532:65532
ENV APP_ENV=production PORT=8090 KALPA_UPDATES=/updates KALPA_REPORTS=/reports KALPA_REPORTS_TOKEN_FILE=/run/secrets/kalpa-reports-token
EXPOSE 8090
HEALTHCHECK --interval=30s --timeout=6s --start-period=10s --retries=3 CMD ["/kalpa-server", "health"]
ENTRYPOINT ["/kalpa-server"]
