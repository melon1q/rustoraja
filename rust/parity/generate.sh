#!/bin/sh
# Rebuilds rust/tests/golden from the original Java sources in src/. Needs only a JDK 17 or later:
# just the ported classes are compiled, and they use nothing outside the JDK.
set -eu
cd "$(dirname "$0")"
rm -rf build
mkdir -p build ../tests/golden
find java -name '*.java' > build/sources.txt
javac -encoding UTF-8 -Xlint:-options -implicit:class -sourcepath ../../src -d build/classes @build/sources.txt
java -cp build/classes bms.player.beatoraja.Golden ../tests/golden
