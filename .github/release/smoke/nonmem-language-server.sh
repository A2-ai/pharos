#!/bin/sh
# Release smoke test for `nonmem-language-server`, run by the shared release workflow on every build machine and again
# in a clean image: sh nonmem-language-server.sh PATH_TO_BINARY, from an empty directory, with VERSION and FIXTURES
# set.
# It runs one Language Server Protocol session over stdin and stdout, the way an editor starts the server: initialize,
# open a control stream, ask for its document symbols, shut down and exit.
set -eu
bin=$1

fail() {
    echo "FAIL  $*" >&2
    [ ! -s out.txt ] || { echo "--- server output" >&2; head -c 2000 out.txt >&2; echo >&2; }
    [ ! -s err.txt ] || { echo "--- server log" >&2; head -c 2000 err.txt >&2; echo >&2; }
    exit 1
}

# The server's version is its own crate version plus the commit it was built from.
got=$("$bin" --version)
case $got in
"nonmem-language-server $VERSION ("[0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f]*")") ;;
*) fail "--version printed '$got', want 'nonmem-language-server $VERSION (COMMIT)'" ;;
esac

# One LSP message: a Content-Length header in bytes, then the JSON body.
msg() {
    printf 'Content-Length: %s\r\n\r\n%s' "$(printf '%s' "$1" | wc -c | tr -d ' ')" "$1"
}

uri="file://$PWD/run002.mod"
# The control stream as a JSON string body: backslashes, quotes and tabs escaped, lines joined with \n.
text=$(awk '{ gsub(/\\/, "\\\\"); gsub(/"/, "\\\""); gsub(/\t/, "\\t"); gsub(/\r/, ""); printf "%s\\n", $0 }' \
    "$FIXTURES/run002/run002.mod")

{
    msg '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}'
    msg '{"jsonrpc":"2.0","method":"initialized","params":{}}'
    msg "{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/didOpen\",\"params\":{\"textDocument\":{\"uri\":\"$uri\",\"languageId\":\"nonmem\",\"version\":1,\"text\":\"$text\"}}}"
    msg "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"textDocument/documentSymbol\",\"params\":{\"textDocument\":{\"uri\":\"$uri\"}}}"
    msg '{"jsonrpc":"2.0","id":3,"method":"shutdown"}'
    msg '{"jsonrpc":"2.0","method":"exit"}'
} > in.txt

status=0
"$bin" < in.txt > out.txt 2> err.txt || status=$?
[ "$status" -eq 0 ] || fail "server exited with status $status"

grep -q '"serverInfo":{"name":"nonmem-language-server"' out.txt || fail "initialize: no serverInfo"
grep -q '"id":1,"result":{"capabilities":' out.txt || fail "initialize: no capabilities"
grep -q '"method":"textDocument/publishDiagnostics"' out.txt || fail "didOpen: no diagnostics published"
for section in PROBLEM INPUT DATA SUBROUTINES PK ERROR THETA OMEGA SIGMA ESTIMATION COV TABLE; do
    grep -q "\"name\":\"\\\$$section\"" out.txt || fail "documentSymbol: no \$$section"
done
grep -q '"id":3,"result":null' out.txt || fail "shutdown: no reply"

echo "ok    $got"
