#!/bin/sh
set -eu

if [ -z "${KELSON_POSTGRES_URL:-}" ]; then
    server=kelson-postgres-$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
    trap 'docker rm -f "$server" >/dev/null 2>&1 || :' EXIT
    trap 'exit 1' HUP INT TERM

    POSTGRES_PASSWORD=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
    export POSTGRES_PASSWORD
    docker run --name "$server" --rm -d --user postgres --cap-drop ALL \
        --memory 1g --memory-swap 1g --tmpfs /var/lib/postgresql:rw,size=512m,mode=1777 \
        -p 127.0.0.1::5432 -e POSTGRES_PASSWORD postgres:18.6 >/dev/null
    address=$(docker port "$server" 5432/tcp)
    export KELSON_POSTGRES_URL="postgres://postgres:$POSTGRES_PASSWORD@$address/postgres"

    # The temporary server used during initialization listens only on a socket.
    tries=0
    until docker exec "$server" pg_isready -q -h 127.0.0.1 -U postgres; do
        tries=$((tries + 1))
        if [ "$tries" -ge 30 ]; then
            echo "PostgreSQL did not start in time." >&2
            exit 1
        fi
        sleep 1
    done
fi

cargo test -p kelson-message --features postgres --lib --test journal -- --ignored --test-threads=1
