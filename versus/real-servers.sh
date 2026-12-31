#!/usr/bin/env bash
# Runs the ignored tests against real servers, and saves the results in parity/results/<date>.txt.
#
# usage: versus/real-servers.sh [name...]     without a name: each server, one after the other
#
# It needs Docker, cargo, curl, openssl and `timeout`, on Linux or macOS. A server gets at most 4 GB of memory and two processors, a port of
# this machine alone, a new password and no data of anybody. It goes away after its tests, with its volumes. The images stay in Docker.
# The licence of SQL Server needs your word: it runs only with ACCEPT_EULA=Y.
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

ALL="azurite cosmos documentdb dts duckdb functions mongodb oracle postgres powershell qdrant redis sql-server"
TARGET=${CARGO_TARGET_DIR:-$PWD/target}
CACHE=$TARGET/real-servers
RESULTS=parity/results/$(date +%F).txt
PASSWORD="Aa1$(openssl rand -hex 16)"
export PASSWORD
umask 077
mkdir -p "$CACHE" parity/results
LOG=$CACHE/log.txt
CONTAINERS=()
TESTS_PID=
HOST_PID=
HOST_APP=

stop_all() {
  [ -z "$TESTS_PID" ] || { kill "$TESTS_PID" && wait "$TESTS_PID"; } 2>/dev/null
  [ -z "$HOST_PID" ] || { kill "$HOST_PID" && wait "$HOST_PID"; } 2>/dev/null
  # The host does not always end the program that it started.
  [ -z "$HOST_APP" ] || pkill -f "^$HOST_APP" 2>/dev/null
  TESTS_PID= HOST_PID= HOST_APP=
  [ ${#CONTAINERS[@]} -eq 0 ] || docker rm --force --volumes "${CONTAINERS[@]}" >/dev/null 2>&1
  CONTAINERS=()
}
# The log can hold the password.
trap 'stop_all; : >"$LOG"' EXIT
trap 'exit 130' INT TERM

# start <image> <memory> [options of docker] -- [arguments of the server]: the name of the container is then in SERVER.
start() {
  local image=$1 memory=$2 options=()
  shift 2
  while [ "$1" != -- ]; do options+=("$1"); shift; done
  shift
  SERVER=af-real-servers-$$-${#CONTAINERS[@]}
  CONTAINERS+=("$SERVER")
  docker image inspect "$image" >/dev/null 2>&1 || docker pull --quiet "$image" >/dev/null || return 1
  docker run --detach --name "$SERVER" --cpus "${CPUS:-2}" --memory "$memory" --memory-swap "$memory" --pids-limit 2048 \
    ${options[@]+"${options[@]}"} "$image" "$@" >/dev/null || return 1
  VERSION="$image $(docker image inspect --format '{{.Id}}' "$image" | cut -c1-19)"
}

# port <port in the container>: its port on this machine.
port() { docker port "$SERVER" "$1" | head -1 | sed 's/.*://'; }

# ready <command...>: waits up to five minutes until the command works.
ready() {
  local end=$((SECONDS + 300))
  until "$@" >/dev/null 2>&1; do
    if [ $SECONDS -ge $end ] || ! docker inspect --format '{{.State.Running}}' "$SERVER" 2>/dev/null | grep -q true; then
      echo "the server is not ready:"
      docker logs "$SERVER" 2>&1 | tail -15 | hide_password
      return 1
    fi
    sleep 1
  done
}
healthy() { docker inspect --format '{{.State.Health.Status}}' "$SERVER" | grep -qx healthy; }
answers() { curl --silent --max-time 5 --output /dev/null "$@"; }
hide_password() { sed "s/$PASSWORD/***/g"; }

# build <crate> [options of cargo]: before the server starts, so it does not wait for the compiler.
build() {
  local crate=$1
  shift
  compile test --package "agent-framework-rust-$crate" "$@" --no-run
}
compile() {
  cargo "$@" --locked --quiet >"$CACHE/build.txt" 2>&1 || { grep -E '^error' -A 12 "$CACHE/build.txt" | head -60; return 1; }
}

# check <crate> [options of cargo] -- [options of the tests]
check() {
  local crate=$1 options=()
  shift
  while [ "$1" != -- ]; do options+=("$1"); shift; done
  shift
  timeout 1200 cargo test --locked --package "agent-framework-rust-$crate" ${options[@]+"${options[@]}"} --no-fail-fast \
    -- --test-threads=1 "$@" >>"$LOG" 2>&1 &
  # `timeout` has a group of processes of its own, so a signal for this script must go on to it. Only `wait` lets the script see a signal.
  TESTS_PID=$!
  wait "$TESTS_PID"
  local status=$?
  TESTS_PID=
  return $status
}

azurite() {
  build azure-storage || return
  # The test has the well-known port and the public account of the emulator.
  start mcr.microsoft.com/azure-storage/azurite:3.38.0 512m -p 127.0.0.1:10000:10000 -- \
    azurite-blob --blobHost 0.0.0.0 --skipApiVersionCheck --disableTelemetry || return
  ready answers http://127.0.0.1:10000/ && check azure-storage -- --ignored
}

cosmos() {
  build cosmos || return
  start mcr.microsoft.com/cosmosdb/linux/azure-cosmos-emulator:vnext-EN20261123 3g -p 127.0.0.1::8081 -e ENABLE_TELEMETRY=false -- \
    --protocol http || return
  AZURE_COSMOS_ENDPOINT=http://127.0.0.1:$(port 8081)
  # The key of each emulator, from the public documentation.
  AZURE_COSMOS_KEY='C2y6yDjf5/R+ob0N8A7Cgv30VRDJIWEHLM+4QDU5DE2nQ9nDuVTqobD4b8mGGyPMbIZnqyMsEcaGQy67XIw/Jw=='
  export AZURE_COSMOS_ENDPOINT AZURE_COSMOS_KEY AZURE_COSMOS_DATABASE_NAME=af AZURE_COSMOS_CONTAINER_NAME=af
  # The emulator does not know enough about vectors, so one test needs a real account.
  ready cosmos_database && check cosmos -- --ignored --skip a_real_account_follows_the_contract
}
cosmos_database() {
  local date key signature
  date=$(LC_ALL=C TZ=GMT date '+%a, %d %b %Y %H:%M:%S GMT')
  key=$(printf %s "$AZURE_COSMOS_KEY" | openssl base64 -d -A | od -An -v -tx1 | tr -d ' \n')
  signature=$(printf 'post\ndbs\n\n%s\n\n' "$(printf %s "$date" | tr '[:upper:]' '[:lower:]')" |
    openssl dgst -sha256 -mac HMAC -macopt "hexkey:$key" -binary | openssl base64 -A | sed 's/+/%2B/g; s,/,%2F,g; s/=/%3D/g')
  curl --silent --max-time 10 --output /dev/null --write-out '%{http_code}' "$AZURE_COSMOS_ENDPOINT/dbs" \
    --header "authorization: type%3Dmaster%26ver%3D1.0%26sig%3D$signature" --header "x-ms-date: $date" \
    --header 'x-ms-version: 2018-12-31' --header 'content-type: application/json' --data '{"id":"af"}' | grep -qE '201|409'
}

documentdb() {
  build documentdb || return
  start ghcr.io/documentdb/documentdb/documentdb-local:pg17-1.3.0 4g -p 127.0.0.1::10260 -e USERNAME=af -e PASSWORD \
    -e DOCUMENTDB_USAGE_TELEMETRY=false --health-interval 3s -- || return
  local options='tls=true&tlsAllowInvalidCertificates=true&authMechanism=SCRAM-SHA-256&directConnection=true'
  export AZURE_DOCUMENTDB_TEST_CONNECTION_STRING="mongodb://af:$PASSWORD@127.0.0.1:$(port 10260)/?$options"
  ready healthy && check documentdb -- --ignored
}

# scheduler <memory>: the emulator of the Durable Task Scheduler.
scheduler() {
  # This is `latest` of 3 December 2026. The newest version with a name, v0.0.10, does not start.
  start mcr.microsoft.com/dts/dts-emulator@sha256:e85c1dff91544917c64bba4c8084444106d62e842f190b5c1fa0f5ecfcf046a3 "$1" -p 127.0.0.1::8080 -- || return
  DTS_EMULATOR_PORT=$(port 8080)
  export DTS_EMULATOR_PORT
  ready answers --http2-prior-knowledge "http://127.0.0.1:$DTS_EMULATOR_PORT/"
}

dts() {
  build durable && scheduler 2g && check durable -- --ignored
}

# No server, but a library that no other check has.
duckdb() {
  local version=2.0.1 system
  case $(uname -sm) in
    'Linux x86_64') system=linux-amd64 ;;
    'Linux aarch64') system=linux-arm64 ;;
    Darwin*) system=osx-universal ;;
    *) echo "no library of DuckDB for this system"; return 1 ;;
  esac
  local folder=$CACHE/duckdb-$version library
  if [ ! -e "$folder/complete" ]; then
    mkdir -p "$folder" &&
      curl --fail --silent --show-error --location "https://github.com/duckdb/duckdb/releases/download/v$version/duckdb-shared-libs-$system.tar.gz" |
      tar -xz -C "$folder" && touch "$folder/complete" || return
  fi
  VERSION="DuckDB $version"
  library=$(dirname "$(find "$folder" -name 'libduckdb.*' | head -1)")
  export DUCKDB_LIB_DIR=$library LD_LIBRARY_PATH=$library DYLD_LIBRARY_PATH=$library
  check duckdb --features driver --
}

# The program of the example runs in a real Functions host, with the emulators of the scheduler and of the storage.
functions() {
  local version=4.17.0 system port=17071
  case $(uname -sm) in
    'Linux x86_64') system=linux-x64 ;;
    'Linux aarch64') system=linux-arm64 ;;
    'Darwin arm64') system=osx-arm64 ;;
    *) echo "no Functions host for this system"; return 1 ;;
  esac
  compile build --package agent-framework-rust-azurefunctions --example functions_app && build azurefunctions --test own || return
  local tools=$CACHE/functions-$version app
  if [ ! -e "$tools/complete" ]; then
    curl --fail --silent --show-error --location --output "$CACHE/functions.zip" \
      "https://github.com/Azure/azure-functions-core-tools/releases/download/$version/Azure.Functions.Cli.$system.$version.zip" &&
      unzip -qo "$CACHE/functions.zip" -d "$tools" && chmod +x "$tools/func" && touch "$tools/complete" || return
    # It is 600 MB.
    rm -f "${CACHE:?}/functions.zip"
  fi
  CPUS=0.5 start mcr.microsoft.com/azure-storage/azurite:3.38.0 512m -p 127.0.0.1::10000 -p 127.0.0.1::10001 -p 127.0.0.1::10002 -- \
    azurite --blobHost 0.0.0.0 --queueHost 0.0.0.0 --tableHost 0.0.0.0 --skipApiVersionCheck --disableTelemetry || return
  # The public account of the emulator.
  local account=devstoreaccount1 storage
  storage="DefaultEndpointsProtocol=http;AccountName=$account;AccountKey=Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw=="
  storage="$storage;BlobEndpoint=http://127.0.0.1:$(port 10000)/$account;QueueEndpoint=http://127.0.0.1:$(port 10001)/$account;TableEndpoint=http://127.0.0.1:$(port 10002)/$account"
  CPUS=0.5 scheduler 1g || return
  VERSION="Azure Functions Core Tools $version, $VERSION"
  # A new folder each time: the host keeps its own files in it.
  app=$(mktemp -d "$CACHE/functions-app.XXXXXX") && "$TARGET/debug/examples/functions_app" write "$app" &&
    cp "$TARGET/debug/examples/functions_app" "$app/app" || return
  cat >"$app/local.settings.json" <<JSON
{"IsEncrypted": false, "Values": {
  "FUNCTIONS_WORKER_RUNTIME": "custom", "TASKHUB_NAME": "default", "AzureWebJobsSecretStorageType": "Files",
  "AzureWebJobsStorage": "$storage",
  "DURABLE_TASK_SCHEDULER_CONNECTION_STRING": "Endpoint=http://127.0.0.1:$DTS_EMULATOR_PORT;Authentication=None"}}
JSON
  # The host is no container, so .NET gets the limits: one processor and 1 GB.
  (cd "$app" && FUNCTIONS_CORE_TOOLS_TELEMETRY_OPTOUT=1 DOTNET_PROCESSOR_COUNT=1 DOTNET_GCHeapHardLimit=0x40000000 HOME="$CACHE" \
    exec "$tools/func" start --port $port >"$CACHE/functions-host.txt" 2>&1) &
  HOST_PID=$!
  HOST_APP=$app/app
  export FUNCTIONS_HOST_URL=http://127.0.0.1:$port
  if ! ready answers --fail "$FUNCTIONS_HOST_URL/api/health"; then
    tail -20 "$CACHE/functions-host.txt"
    return 1
  fi
  check azurefunctions --test own -- --ignored real_host
}

mongodb() {
  build mongodb || return
  MONGODB_INITDB_ROOT_PASSWORD=$PASSWORD start mongodb/mongodb-atlas-local:8.0 4g -p 127.0.0.1::27017 -e MONGODB_INITDB_ROOT_USERNAME=af \
    -e MONGODB_INITDB_ROOT_PASSWORD -e DO_NOT_TRACK=1 -e MONGOT_LOG_FILE=/dev/stderr --health-interval 3s -- || return
  export MONGODB_TEST_URI="mongodb://af:$PASSWORD@127.0.0.1:$(port 27017)/?directConnection=true"
  ready healthy && ready mongodb_index && check mongodb -- --ignored
}
# The first index of a new server can need some minutes. It is not a part of the test.
mongodb_index() {
  URI="mongodb://af:$PASSWORD@127.0.0.1/?directConnection=true" docker exec -e URI "$SERVER" mongosh --quiet --nodb --eval '
    const items = connect(process.env.URI).getSiblingDB("first").items;
    if (!items.exists()) {
      items.insertOne({ vector: [1, 0, 0] });
      items.createSearchIndex("first", "vectorSearch", { fields: [{ type: "vector", path: "vector", numDimensions: 3, similarity: "cosine" }] });
    }
    if (!items.getSearchIndexes().some((index) => index.queryable)) quit(1);'
}

oracle() {
  build oracle || return
  ORACLE_PASSWORD=$PASSWORD APP_USER_PASSWORD=$PASSWORD start gvenzl/oracle-free:23-slim-faststart 4g -p 127.0.0.1::1521 \
    -e ORACLE_PASSWORD -e APP_USER=AFTEST -e APP_USER_PASSWORD -- || return
  export ORACLE_TEST_DSN="127.0.0.1:$(port 1521)/FREEPDB1" ORACLE_TEST_USER=AFTEST ORACLE_TEST_PASSWORD=$PASSWORD
  ready oracle_ready && check oracle -- --ignored
}
oracle_ready() { docker logs "$SERVER" 2>&1 | grep -q 'DATABASE IS READY TO USE'; }

postgres() {
  build postgres || return
  POSTGRES_PASSWORD=$PASSWORD start pgvector/pgvector:pg17 1g -p 127.0.0.1::5432 -e POSTGRES_PASSWORD -- || return
  export POSTGRES_TEST_CONNECTION_STRING="host=127.0.0.1 port=$(port 5432) user=postgres password=$PASSWORD dbname=postgres"
  # The first start has a server for the setup, which listens only on a socket.
  ready docker exec "$SERVER" pg_isready --host 127.0.0.1 --username postgres &&
    docker exec "$SERVER" psql --username postgres --quiet --command 'CREATE EXTENSION IF NOT EXISTS vector' && check postgres -- --ignored
}

powershell() {
  command -v pwsh >/dev/null || { echo "there is no \`pwsh\` on this machine"; return 3; }
  VERSION="$(pwsh --version) on $(uname -s)"
  check tools --test tools --test dotnet -- --ignored
}

qdrant() {
  build qdrant || return
  QDRANT__SERVICE__API_KEY=$PASSWORD start qdrant/qdrant:v1.21.0 1g -p 127.0.0.1::6333 -e QDRANT__SERVICE__API_KEY \
    -e QDRANT__TELEMETRY_DISABLED=true -- || return
  export QDRANT_TEST_URL="http://127.0.0.1:$(port 6333)" QDRANT_API_KEY=$PASSWORD
  ready answers --fail "$QDRANT_TEST_URL/readyz" && check qdrant -- --ignored
}

redis() {
  build redis || return
  # shellcheck disable=SC2016 # The shell of the container reads the variable, so `ps` does not show the password.
  start redis:8.12 1g -p 127.0.0.1::6379 -e PASSWORD -- \
    sh -c 'echo "requirepass $PASSWORD" >/tmp/redis.conf && exec docker-entrypoint.sh redis-server /tmp/redis.conf' || return
  export REDIS_VECTOR_TEST_URL="redis://:$PASSWORD@127.0.0.1:$(port 6379)"
  ready redis_ready && check redis -- --ignored
}
redis_ready() { REDISCLI_AUTH=$PASSWORD docker exec -e REDISCLI_AUTH "$SERVER" redis-cli ping | grep -q PONG; }

sql_server() {
  [ "${ACCEPT_EULA:-}" = Y ] || { echo "read the licence of SQL Server and set ACCEPT_EULA=Y"; return 3; }
  build sql-server || return
  MSSQL_SA_PASSWORD=$PASSWORD start mcr.microsoft.com/mssql/server:2025-latest 3g -p 127.0.0.1::1433 -e ACCEPT_EULA=Y -e MSSQL_PID=Developer \
    -e MSSQL_MEMORY_LIMIT_MB=2048 -e MSSQL_SA_PASSWORD -- || return
  export SQL_SERVER_TEST_CONNECTION_STRING="Server=127.0.0.1,$(port 1433);Database=af;UID=sa;PWD=$PASSWORD;TrustServerCertificate=yes"
  ready sql_server_database && check sql-server -- --ignored
}
sql_server_database() {
  SQLCMDPASSWORD=$PASSWORD docker exec -e SQLCMDPASSWORD "$SERVER" /opt/mssql-tools18/bin/sqlcmd -C -b -S 127.0.0.1 -U sa \
    -Q "IF DB_ID('af') IS NULL CREATE DATABASE af; ALTER DATABASE af SET ONLINE"
}

# save <name>: replaces the part of this server in the file of today. Only the names and the ends of the tests go into it.
save() {
  local new=$CACHE/results.txt
  [ -e "$RESULTS" ] || echo "# Tests that need a real server or a library. versus/real-servers.sh writes this file." >"$RESULTS"
  awk -v name="$1:" '/^# [a-z-]+: /{skip = $2 == name} !skip && NF' "$RESULTS" >"$new"
  {
    echo "# $1: $VERSION"
    awk '/^ *Running tests\//{head = $1 " " $2} /^ *Running unittests|Doc-tests/{head = ""}
         /^test .* \.\.\. (ok|FAILED)$/{if (head != "") {if (head != last) print head; last = head; print}}' "$LOG"
  } >>"$new"
  awk 'NR > 1 && /^# /{print ""} {print}' "$new" >"$RESULTS"
}

failed=()
for name in ${@:-$ALL}; do
  case " $ALL " in *" $name "*) ;; *) echo "there is no server $name, only: $ALL"; exit 64 ;; esac
  echo "== $name"
  : >"$LOG"
  VERSION=
  "${name//-/_}"
  status=$?
  # What the servers wrote, before they go away.
  [ $status -eq 0 ] || for server in ${CONTAINERS[@]+"${CONTAINERS[@]}"}; do
    docker logs "$server" 2>&1
  done | hide_password >"$CACHE/$name-server.txt"
  stop_all
  if [ $status -eq 3 ] && [ ! -s "$LOG" ]; then
    echo "skipped"
    continue
  fi
  hide_password <"$LOG" >"$CACHE/$name.txt"
  passed=$(grep -cE '^test .* \.\.\. ok$' "$LOG")
  if [ $status -ne 0 ] || [ "$passed" -eq 0 ]; then
    failed+=("$name")
    grep -E '^test .* FAILED$|^FAILED|panicked|^error' -A 12 "$CACHE/$name.txt" | cut -c1-400 | head -80
    echo "the servers wrote into $CACHE/$name-server.txt"
  fi
  [ ! -s "$LOG" ] || save "$name"
  echo "$passed passed, $(grep -cE '^test .* \.\.\. FAILED$' "$LOG") failed; the whole output is in $CACHE/$name.txt"
  # It can hold the password.
  : >"$LOG"
done
if [ ${#failed[@]} -gt 0 ]; then
  echo "failed: ${failed[*]}"
  exit 1
fi
echo "saved in $RESULTS"
