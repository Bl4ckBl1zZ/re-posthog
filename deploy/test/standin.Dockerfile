# Stands in for the app image in the tests of install, update, backup and restore,
# until the server itself stores events. Build it from the repository root.
FROM alpine@sha256:deacde40308b959536d03736c06b3d40e090189155a25fe244ec5c606cf9dc2e
RUN apk add --no-cache python3 py3-psycopg2 && mkdir /data && chown 65532:65532 /data
COPY migrations /migrations
COPY --chmod=755 deploy/test/standin.py /analytics
ARG VERSION=1 BROKEN=
ENV VERSION=$VERSION BROKEN=$BROKEN
USER 65532:65532
ENTRYPOINT ["/analytics"]
CMD ["serve"]
