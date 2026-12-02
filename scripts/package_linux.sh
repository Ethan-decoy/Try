#!/usr/bin/env bash
set -euo pipefail

task_root=$(cd "$(dirname "$0")/.." && pwd)
cd "$task_root"
task_output="$task_root/local_artifacts/releases/linux_x64"
if [ -e "$task_output" ]; then
    echo "Release directory already exists; inspect it before replacing it" >&2
    exit 1
fi
task_appdir="$task_output/appdir"
task_tools="$task_output/tools"
mkdir -p "$task_appdir/usr/bin" "$task_appdir/usr/share/doc/try" "$task_tools" "$task_output/download"
cp local_artifacts/target/release/try "$task_appdir/usr/bin/try"
chmod +x "$task_appdir/usr/bin/try"
task_version=$(local_artifacts/target/release/try --distribution-info | python3 -c 'import json,sys; print(json.load(sys.stdin)["version"])')
cat > "$task_output/try.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Try
Comment=A little practice, now and then.
Exec=try
Icon=try
Terminal=false
Categories=Education;
DESKTOP
cp assets/app_icon.svg "$task_output/try.svg"

download_verified() {
    curl --fail --location --retry 3 "$1" --output "$2"
    printf '%s  %s\n' "$3" "$2" | sha256sum --check --strict
    chmod +x "$2"
}
# Use versioned packaging tools and verify their exact digests.
download_verified 'https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage' "$task_tools/linuxdeploy-x86_64.AppImage" 'c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d'
download_verified 'https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage' "$task_tools/appimagetool-x86_64.AppImage" 'ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0'
# Keep this binary digest and license commit aligned with prepare_appimage_runtime.py.
download_verified 'https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64' "$task_tools/runtime-x86_64" '617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46'
curl --fail --location --retry 3 'https://raw.githubusercontent.com/AppImage/type2-runtime/fedfad51acc2860b2916a1eef32ba4a500ff31ef/LICENSE' --output "$task_appdir/usr/share/doc/try/appimage_runtime_license"
python3 scripts/prepare_appimage_runtime.py --source-dir "$task_output/runtime_sources" --notice-dir "$task_appdir/usr/share/doc/try/appimage_runtime"
mkdir "$task_output/sources_download"
task_sources="$task_output/sources_download/try_linux_x64_runtime_sources_${task_version}.tar.gz"
tar -czf "$task_sources" -C "$task_output" runtime_sources
(cd "$task_output/sources_download" && sha256sum "$(basename "$task_sources")" > "$(basename "$task_sources").sha256")

export APPIMAGE_EXTRACT_AND_RUN=1
task_image="$task_output/download/try_linux_x64_${task_version}.AppImage"
# Winit loads these X11 libraries dynamically, so ldd cannot discover them.
task_extra=()
for task_name in libXcursor.so.1 libXrandr.so.2 libXi.so.6 libxkbcommon-x11.so.0 libwayland-client.so.0; do
    task_library=$(ldconfig -p | awk -v name="$task_name" '$1 == name && /x86-64/ {print $NF}')
    test -n "$task_library"
    task_extra+=(--library "$task_library")
done
"$task_tools/linuxdeploy-x86_64.AppImage" --appdir "$task_appdir" --executable "$task_appdir/usr/bin/try" --desktop-file "$task_output/try.desktop" --icon-file "$task_output/try.svg" "${task_extra[@]}"
python3 scripts/collect_linux_notices.py "$task_appdir"
ARCH=x86_64 "$task_tools/appimagetool-x86_64.AppImage" --no-appstream --runtime-file "$task_tools/runtime-x86_64" "$task_appdir" "$task_image"
python3 scripts/check_unix_release.py --output "$task_output/check.json" -- "$task_image" --appimage-extract-and-run
dbus-run-session -- xvfb-run -a python3 scripts/check_unix_release.py --smoke --output "$task_output/startup_check.json" -- "$task_image" --appimage-extract-and-run
dbus-run-session -- xvfb-run -a python3 scripts/check_in_app_update.py --executable "$task_image" --helper "$task_appdir/usr/bin/try" --output "$task_output/update_install_check.json"
(cd "$task_output/download" && sha256sum "$(basename "$task_image")" > "$(basename "$task_image").sha256")
echo "Packaged: $task_image"
