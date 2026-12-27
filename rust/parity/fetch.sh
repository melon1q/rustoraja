#!/bin/sh
# Downloads the libraries that the Java sources refer to into the directory given as the argument.
# The versions are those of build.gradle(.kts); see the dependencies there.
set -eu
mkdir -p "$1"
cd "$1"
base=${MAVEN_CENTRAL:-https://repo1.maven.org/maven2}
while read -r group artifact version classifier; do
    file=$artifact-$version${classifier:+-$classifier}.jar
    [ -s "$file" ] && continue
    path=$(echo "$group" | tr . /)/$artifact/$version/$file
    curl -sSf --retry 3 --retry-delay 1 -m 120 -o "$file.part" "$base/$path"
    mv "$file.part" "$file"
done <<LIST
com.badlogicgames.gdx gdx 1.14.2
com.badlogicgames.gdx gdx-freetype 1.14.2
com.badlogicgames.gdx gdx-backend-lwjgl3 1.14.2
com.badlogicgames.gdx gdx-jnigen-loader 2.5.2
com.badlogicgames.jlayer jlayer 1.0.2-gdx
org.jcraft jorbis 0.0.17
com.badlogicgames.gdx-controllers gdx-controllers-core 2.2.4
com.badlogicgames.gdx-controllers gdx-controllers-desktop 2.2.4
net.java.jinput jinput 2.0.10
com.badlogicgames.jamepad jamepad 2.30.0.0
org.lwjgl lwjgl 3.4.3
org.lwjgl lwjgl-glfw 3.4.3
org.lwjgl lwjgl-jemalloc 3.4.3
org.lwjgl lwjgl-openal 3.4.3
org.lwjgl lwjgl-opengl 3.4.3
org.lwjgl lwjgl-stb 3.4.3
org.lwjgl lwjgl-sdl 3.4.3
org.apache.commons commons-compress 1.28.0
commons-dbutils commons-dbutils 1.8.1
org.xerial sqlite-jdbc 3.54.1.0
com.github.junrar junrar 8.1.2
org.bytedeco javacpp 1.5.14
org.bytedeco javacv 1.5.14
org.bytedeco ffmpeg 8.1.2-1.5.14
commons-io commons-io 2.20.0
org.apache.commons commons-lang3 3.18.0
commons-codec commons-codec 1.19.0
org.slf4j slf4j-api 2.0.20
com.badlogicgames.gdx gdx-platform 1.14.2 natives-desktop
org.openjfx javafx-base 17.0.13 linux
org.openjfx javafx-graphics 17.0.13 linux
org.openjfx javafx-controls 17.0.13 linux
org.openjfx javafx-fxml 17.0.13 linux
org.openjfx javafx-swing 17.0.13 linux
org.openjfx javafx-media 17.0.13 linux
LIST
