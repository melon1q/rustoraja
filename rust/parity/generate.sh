#!/bin/sh
# Rebuilds rust/tests/golden from the original Java sources in src/. Needs a JDK 17 or later, and
# downloads the libraries of the original to parity/build/jars (JARS=directory uses another one).
# Only the classes that the recorders refer to are compiled.
set -eu
cd "$(dirname "$0")"
jars=${JARS:-build/jars}
./fetch.sh "$jars"
rm -rf build/classes
mkdir -p build ../tests/golden
find java -name '*.java' > build/sources.txt
classpath=$(printf '%s:' "$jars"/*.jar)
for library in java-discord-rpc-2.0.1-all jbms-parser jbmstable-parser jflac-codec-1.5.3 jportaudio \
    tarsosdsp-latest luaj-jse; do
    classpath=$classpath../../lib/$library.jar:
done
javac -encoding UTF-8 -proc:none -nowarn -Xlint:-options -implicit:class -classpath "$classpath" \
    -sourcepath ../../src:../../test -d build/classes @build/sources.txt
LC_ALL=C.UTF-8 java ${JAVA_OPTS:-} -cp "build/classes:$classpath" bms.player.beatoraja.Golden ../tests/golden "$@"
