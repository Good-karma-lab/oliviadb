#!/bin/sh
# psql 16 from a throwaway container, for tests that need a real psql on a machine without
# one: OLIVIADB_PSQL=$PWD/tools/psql-docker.sh cargo test -p oliviadb-server --test sql_native
# A connection string naming 127.0.0.1 is pointed at the host as the container sees it
# (host.docker.internal on Docker Desktop; set OLIVIADB_PSQL_HOST on other setups).
# The container is removed when psql ends.
set -eu
host="${OLIVIADB_PSQL_HOST:-host.docker.internal}"
n=$#
while [ "$n" -gt 0 ]; do
  a=$1
  shift
  set -- "$@" "$(printf '%s' "$a" | sed "s/127\\.0\\.0\\.1/$host/g")"
  n=$((n - 1))
done
exec docker run --rm -i -e PGPASSWORD -e PGCONNECT_TIMEOUT=10 --add-host=host.docker.internal:host-gateway \
  "${OLIVIADB_PSQL_IMAGE:-postgres:16}" psql "$@"
