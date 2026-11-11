#!/bin/sh
# Install only SVMonitor's GNOME 51 extension; never restart desktop session.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
UUID="svmonitor@svmonitor.local"
SRC="${SV_EXTENSION_SRC:-$ROOT/gnome-extension/$UUID}"
DEST="${XDG_DATA_HOME:-$HOME/.local/share}/gnome-shell/extensions/$UUID"
ACTION="${1:-install}"

case "$ACTION" in
    install|disable) ;;
    *)
        printf 'Usage: %s [install|disable]\n' "$0" >&2
        exit 2
        ;;
esac

if ! command -v gjs >/dev/null 2>&1; then
    printf 'Error: gjs is required to manage GNOME Shell extensions\n' >&2
    exit 1
fi

run_gjs() {
    code=$1
    shift
    if [ -n "${DBUS_SESSION_BUS_ADDRESS:-}" ] || [ "${GSETTINGS_BACKEND:-}" = "keyfile" ]; then
        gjs -c "$code" "$@"
    elif command -v dbus-run-session >/dev/null 2>&1; then
        dbus-run-session -- gjs -c "$code" "$@"
    else
        gjs -c "$code" "$@"
    fi
}

GJS_HELPER='
const {Gio} = imports.gi;
const [action, uuid, path1] = ARGV;

const schemaSource = Gio.SettingsSchemaSource.get_default();
if (!schemaSource || !schemaSource.lookup("org.gnome.shell", true)) {
    printerr("Error: org.gnome.shell schema not found");
    imports.system.exit(1);
}

if (action === "validate") {
    const src = path1;
    const metaFile = Gio.File.new_for_path(src + "/metadata.json");
    const extFile = Gio.File.new_for_path(src + "/extension.js");
    if (!metaFile.query_exists(null)) {
        printerr("Error: Missing metadata.json in " + src);
        imports.system.exit(1);
    }
    if (!extFile.query_exists(null)) {
        printerr("Error: Missing extension.js in " + src);
        imports.system.exit(1);
    }

    let bytes;
    try {
        [, bytes] = metaFile.load_contents(null);
    } catch (e) {
        printerr("Error: Failed to read metadata.json: " + e.message);
        imports.system.exit(1);
    }

    let meta;
    try {
        meta = JSON.parse(new TextDecoder().decode(bytes));
    } catch (e) {
        printerr("Error: Invalid metadata.json: " + e.message);
        imports.system.exit(1);
    }

    if (!meta || typeof meta !== "object" || Array.isArray(meta)) {
        printerr("Error: metadata.json must be a JSON object");
        imports.system.exit(1);
    }
    if (meta.uuid !== uuid) {
        printerr("Error: metadata.json uuid \"" + meta.uuid + "\" does not match expected \"" + uuid + "\"");
        imports.system.exit(1);
    }
    if (!Array.isArray(meta["shell-version"]) || meta["shell-version"].length === 0) {
        printerr("Error: metadata.json must contain a non-empty shell-version array");
        imports.system.exit(1);
    }
    imports.system.exit(0);
}

const settings = new Gio.Settings({ schema_id: "org.gnome.shell" });

function updateStrv(key, updater) {
    if (!settings.is_writable(key)) {
        printerr("Error: org.gnome.shell " + key + " is not writable (mandatory policy)");
        imports.system.exit(1);
    }
    const current = settings.get_strv(key);
    const updated = updater(current);
    if (!settings.set_strv(key, updated)) {
        printerr("Error: Failed to set org.gnome.shell " + key);
        imports.system.exit(1);
    }
    Gio.Settings.sync();
    const readback = settings.get_strv(key);
    if (readback.length !== updated.length || !readback.every((v, i) => v === updated[i])) {
        printerr("Error: Persist verification failed for org.gnome.shell " + key);
        imports.system.exit(1);
    }
}

if (action === "persist-install") {
    const dest = path1;
    updateStrv("disabled-extensions", list => list.filter(id => id !== uuid));
    updateStrv("enabled-extensions", list => list.includes(uuid) ? list : [...list, uuid]);

    print("Installed " + dest);

    if (settings.get_boolean("disable-user-extensions")) {
        print("Warning: GNOME Shell user extensions are globally disabled (org.gnome.shell disable-user-extensions is true).");
        print("Extension registered in persistent settings, but will remain inactive until user extensions are enabled.");
        imports.system.exit(10);
    }
} else if (action === "persist-disable") {
    updateStrv("enabled-extensions", list => list.filter(id => id !== uuid));
    updateStrv("disabled-extensions", list => list.includes(uuid) ? list : [...list, uuid]);

    print("Disabled " + uuid);
}
'

if [ "$ACTION" = "install" ]; then
    # 1. Validate source files and metadata
    run_gjs "$GJS_HELPER" "validate" "$UUID" "$SRC"

    # 2. Copy runtime files to destination, skipping test modules
    mkdir -p "$DEST"
    for f in "$SRC"/*; do
        [ -f "$f" ] || continue
        base=$(basename "$f")
        case "$base" in
            test_*) continue ;;
            *) cp -f "$f" "$DEST/$base" ;;
        esac
    done

    # 3. Persist enable in GSettings
    rc=0
    run_gjs "$GJS_HELPER" "persist-install" "$UUID" "$DEST" || rc=$?
    if [ "$rc" -eq 10 ]; then
        exit 0
    elif [ "$rc" -ne 0 ]; then
        exit "$rc"
    fi

    # 4. Live request in running session
    if command -v gnome-extensions >/dev/null 2>&1 && gnome-extensions enable "$UUID" >/dev/null 2>&1; then
        printf 'Enabled in running GNOME Shell session settings; check gnome-extensions info for runtime errors. Updated code takes effect on next login.\n'
    else
        printf 'Extension enabled in persistent settings. Discovery and activation will complete automatically on next login.\n'
    fi
elif [ "$ACTION" = "disable" ]; then
    # 1. Persist disable in GSettings
    run_gjs "$GJS_HELPER" "persist-disable" "$UUID" ""

    # 2. Live disable in running session
    if command -v gnome-extensions >/dev/null 2>&1; then
        gnome-extensions disable "$UUID" >/dev/null 2>&1 || true
    fi
fi
