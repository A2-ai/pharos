#!/bin/sh
# Release smoke test for `pharos`, run by the shared release workflow on every build machine and again in a clean
# image: sh pharos.sh PATH_TO_BINARY, from an empty directory, with VERSION and FIXTURES set. NONMEM is not installed
# there, so this reads and rewrites the outputs of a finished run (fixtures/run002, from
# components/nonmem/test_data/run_output) instead of running one.
set -eu
bin=$1

fail() {
    echo "FAIL  $*" >&2
    exit 1
}

got=$("$bin" --version)
[ "$got" = "pharos $VERSION" ] || fail "--version printed '$got', want 'pharos $VERSION'"

cp "$FIXTURES/pharos.toml" .
cp -R "$FIXTURES/run002" .
chmod -R u+w run002

# Reads the .lst, .ext, .cov, .cor, .grd and .shk files of the run.
"$bin" nonmem summary run002 --json > summary.json
grep -q '"number_subjects": 30' summary.json || fail "summary: wrong number of subjects"
grep -q '"ofv": -103.468' summary.json || fail "summary: wrong objective function value"
grep -q '"shrinkage": 15.4384' summary.json || fail "summary: shrinkage missing"
"$bin" nonmem summary run002 > summary.txt
grep -q 'Base one-compartment oral absorption model' summary.txt || fail "summary table: problem missing"

# Parses the control stream and writes a new one with the final estimates.
cp run002/run002.mod .
"$bin" nonmem copy --from run002.mod --to run004.mod --description smoke --update all --ext-file run002/run002.ext
grep -q '^(0, 1.2468) *; TVCL' run004.mod || fail "copy: THETA not updated"
grep -q '^0.13042 *; ETA(CL)' run004.mod || fail "copy: OMEGA not updated"
grep -q 'FILE=run004.tab' run004.mod || fail "copy: table file not renamed"
if grep -q 'run002' run004.mod; then fail "copy: run002 still named in run004.mod"; fi

echo "ok    pharos $VERSION"
