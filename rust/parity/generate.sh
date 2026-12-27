#!/bin/sh
# Rebuilds rust/tests/golden from the original Java sources in src/. Needs only a JDK 17 or later:
# just the ported classes are compiled. The only library they refer to is the BMS parser in lib/.
set -eu
cd "$(dirname "$0")"
rm -rf build
mkdir -p build ../tests/golden
find java -name '*.java' > build/sources.txt
javac -encoding UTF-8 -Xlint:-options -implicit:class -classpath ../../lib/jbms-parser.jar -sourcepath ../../src -d build/classes @build/sources.txt
java ${JAVA_OPTS:-} -cp build/classes:../../lib/jbms-parser.jar bms.player.beatoraja.Golden ../tests/golden
